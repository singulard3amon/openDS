//! Gameplay world: the hero, NPCs, their skinning, melee hit resolution and respawn.
//! GL-free so it can be unit tested; `bin/play.rs` renders `World::instances`.
use crate::actor::{self, Controls, Hero, Npc};
use crate::character::Character;
use crate::collide::Collider;
use crate::combat::{self, Attack};
use crate::flver::Affine;
use crate::gameparam::GameParams;

/// DS1's camera, LockCamParam row 0 (the default; other rows are per area and boss): 4 m behind
/// a point 1.42 m above the hero's feet, 43 degrees of vertical field of view. With these the
/// hero stands 0.40-0.93 of the screen high by the Asylum's bonfire, as in part 1 at 6:42
/// (0.40-0.92).
/// Seconds between a ground's chained effects (the swamp's 4020, which runs out into 4021, a
/// poison buildup of 3): fextralife gives the Blighttown swamp's buildup as 25 a second
/// ("Build-up 25/s") and wikidot 3 per hit, so a hit every 0.12 s [?]. The ground's plain
/// state effects (water's slowdown 4100) are renewed every frame while standing there.
pub const GROUND_EFFECT_PERIOD: f32 = 0.12;
/// How deep the hero wades on a floating-surface material (HitMtrlParam floorHeightType 1:
/// water and swamp; its paramdef: "for floating items on the water surface"). The collision
/// lies on the water's surface, and DS1 shows the legs under it (Darkroot's lake, part 2
/// 11:40; Blighttown's swamp, part 3 5:28). Fitted by eye [?]; the lake's own bed is 0.57 m
/// below its surface.
pub const WADE_DEPTH: f32 = 0.35;
/// How fast the wading depth follows the ground (m/s): stepping in and out of water.
const WADE_RATE: f32 = 2.0;

/// How far under a seen-only object's mesh ([`crate::map::VISUAL_ONLY`]) the floor's material
/// still counts: the Demon Ruins' lava surface (o4500, entity 1411100) lies 0.1-0.26 m over
/// the lava's collision. (A scan of every map: only objects without Havok files lie this
/// close over water, swamp or lava besides solid ones, which keep their own ground.)
pub const MATERIAL_SKIN: f32 = 0.3;

/// The hit material (HitMtrlParam row) straight under a body standing at `pos`; None in the
/// air or on ground without one. On a seen-only object's mesh, the floor's up to
/// [`MATERIAL_SKIN`] under it (DS1 gives such objects no collision: the body is in the water).
pub fn ground_material(col: &Collider, mats: &[u32], pos: [f32; 3]) -> Option<u32> {
    let mut s = col.surfaces(pos[0], pos[2], pos[1] + 0.3, 0.6 + MATERIAL_SKIN);
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    let top = s.first()?.0;
    for &(y, i) in &s {
        match mats.get(i).copied() {
            Some(crate::map::VISUAL_ONLY) if top - y <= MATERIAL_SKIN => continue,
            Some(m) if m != u32::MAX && m != crate::map::VISUAL_ONLY && top - y <= MATERIAL_SKIN => return Some(m),
            _ => return None,
        }
    }
    None
}

/// The SpEffects a hit material gives whoever stands on it (spEffectIdOnHit0/1: water's 4100
/// slowdown; the swamp adds 4020, its poison).
pub fn ground_effects(gp: &GameParams, material: u32) -> Vec<i64> {
    crate::speffect::ids_of(gp, "HitMtrlParam", material as i64, &["spEffectIdOnHit0", "spEffectIdOnHit1"])
}

/// Whether the hero wades on this material (floorHeightType 1: water and swamp).
pub fn ground_floats(gp: &GameParams, material: u32) -> bool {
    gp.int("HitMtrlParam", material as i64, "floorHeightType") == Some(1)
}

pub const CAM_DIST: f32 = 4.0;
pub const CAM_HEIGHT: f32 = 1.42;
/// Vertical field of view (radians): LockCamParam `camFovY` 43 degrees.
pub const CAM_FOVY: f32 = 43.0 * std::f32::consts::PI / 180.0;
/// How the camera's distance follows walls between it and the hero (time constants, s): in
/// quickly when one cuts in, back out slowly once clear, so a ray grazing a stair rail doesn't
/// make it jump; and never more than [`CAM_WALL_GRACE`] (m) past the free distance, which already
/// stops 0.3 m short of the wall.
const CAM_IN_LAG: f32 = 0.06;
/// The field of view eases between cameras (s).
const CAM_FOV_LAG: f32 = 0.4;
const CAM_OUT_LAG: f32 = 0.3;
const CAM_WALL_GRACE: f32 = 0.2;
/// The camera's height follows the hero smoothly (time constant, s): stairs lift him a step at a
/// time, and DS1's camera glides over them.
const CAM_Y_LAG: f32 = 0.08;
/// ... but never trails him by more than this (m): falls, lifts, warps.
const CAM_Y_MAX_LAG: f32 = 0.3;
/// The drawn body's ease over steps: tighter than the camera's, so his feet stay within a
/// few centimetres of the steps (0.3 m of lag sank them 22 cm).
const DRAW_Y_LAG: f32 = 0.1;
const DRAW_Y_MAX_LAG: f32 = 0.15;
/// The smoothing of the stairs' vertical speed the body rides (s): a flight's slope, not
/// each step's jump.
const DRAW_VY_LAG: f32 = 0.2;
/// Hero hit capsule.
pub const HERO_RADIUS: f32 = 0.4;
pub const HERO_HEIGHT: f32 = 1.7;
/// Distance within which enemies show their health bar.
pub const ENEMY_BAR_RANGE: f32 = 20.0;
/// Object attack of a roll (approximation): smashes barrels and crates, not walls or floors.
const ROLL_OBJ_ATK: f32 = 10.0;
/// Lock-on: acquisition range, cone around the camera direction, and break distance.
pub const LOCK_DIST: f32 = 15.0;
const LOCK_CONE: f32 = 1.2;
const LOCK_BREAK: f32 = 20.0;
/// A summoned phantom takes on enemies within this distance (m).
const ALLY_RANGE: f32 = 20.0;

/// How thick a tail is to a swing, from the NPC's body radius (NpcParam hitRadius). Not in
/// the data we read: DS1 hits the tail's own capsules (its ragdoll's).
fn tail_radius(body: f32) -> f32 {
    (body * 0.4).clamp(0.3, 1.0)
}
/// Seconds for a phantom to rise at its sign, or to fade away when it leaves.
const PHANTOM_FADE: f32 = 1.5;
/// Victim distance in front of the hero during a backstab/riposte.
const THROW_GAP: f32 = 0.9;
/// Seconds after death before the hero respawns at the bonfire/spawn point.
pub const RESPAWN_DELAY: f32 = 4.5;
/// Attack used when an attack is missing from the params or hit dummies are absent.
/// The light attack's BehaviorParam_PC judge (stamina cost): the first swing's TAE judge
/// event in the weapon's motion group.
pub fn attack_judge(clips: &actor::Clips, c: &Character) -> Option<i64> {
    first_judge(clips.attacks.first()?, c)
}

/// The heavy attack's judge (its own stamina row), as [`attack_judge`].
pub fn heavy_judge(clips: &actor::Clips, c: &Character) -> Option<i64> {
    first_judge(clips.heavy.first()?, c)
}

fn first_judge(clip: &usize, c: &Character) -> Option<i64> {
    c.anims.events(&c.anims.clip_names[*clip])?.events.iter().find(|ev| ev.kind == 1).map(|ev| ev.arg_i32(2) as i64)
}

fn fallback_attack(hero: bool) -> Attack {
    Attack { stam_dmg: 20.0, poise_dmg: 10.0, ..Attack::new(if hero { 80.0 } else { 60.0 }, 0.5, [-1, -1]) }
}

/// Souls and item drops for a killed NPC.
fn reward_kill(params: &GameParams, progress: &mut crate::progress::Progress, rng: &mut crate::inventory::Rng, drops: &mut Vec<Drop>, n: &Npc, discovery_bonus: bool) {
    progress.souls += n.stats.souls;
    let discovery = crate::progress::item_discovery(progress.humanity, discovery_bonus);
    // Rolled as if nothing were picked up yet: the pickup leaves what its flag says is taken.
    if let Some(d) = Drop::of(params, n, &Default::default(), rng, discovery) {
        crate::logln!("{} dropped {:?}", n.name, d.items);
        drops.push(d);
    }
}

/// Items a killed enemy dropped, lying where it fell until the hero picks them up.
#[derive(Debug, Clone, PartialEq)]
pub struct Drop {
    pub pos: [f32; 3],
    /// Each item with its lot row's pickup flag (ItemLotParam getItemFlagId; 0 or less: none).
    /// Picking the drop up sets the flags, and an item whose flag is already set stays behind,
    /// so a unique drop comes once.
    pub items: Vec<(crate::inventory::Item, i64)>,
    /// The enemy's entity id (-1 none): EMEVD ForceCharacterTreasure puts no second drop
    /// down for it.
    pub from: i32,
}

impl Drop {
    /// `n`'s NpcParam item lots rolled at item discovery `discovery`, skipping rows whose flag
    /// is set in `flags`, where it stands. None if nothing comes of them.
    pub fn of(params: &GameParams, n: &Npc, flags: &crate::talk::Flags, rng: &mut crate::inventory::Rng, discovery: i64) -> Option<Drop> {
        let items: Vec<_> = n.stats.item_lots.iter().flat_map(|&lot| crate::inventory::roll_lot(params, lot, flags, rng, discovery)).collect();
        (!items.is_empty()).then(|| Drop { pos: n.pos, items, from: n.entity })
    }

    /// Whether picking it up would still give something.
    pub fn available(&self, flags: &crate::talk::Flags) -> bool {
        self.items.iter().any(|&(_, f)| f <= 0 || !crate::event::flag(flags, f))
    }
}

/// The last bonfire rested at: the hero respawns there, travelling back to its map after
/// dying elsewhere (DS1 maps share one world coordinate frame).
#[derive(Debug, Clone, PartialEq)]
pub struct Home {
    pub map: String,
    pub pos: [f32; 3],
    pub facing: f32,
}

/// DS1's item menu: A on an inventory item (part 3 at 59:37, 1:13:48; a PTDE screenshot
/// 21_41_51's key guide "A: Menu"). Its entries are menu FMG 70 111013, 111010, 111011, 111012.
pub const ITEM_MENU: [&str; 4] = ["Use Item", "Drop", "Change Order", "Reset Order"];
/// The inventory's subtitle while an entry is lit (menu FMG 80 11007, 11004, 11005, 11006).
pub const ITEM_MENU_HELP: [&str; 4] = ["Use selected item", "Drop selected item", "Rearrange item order", "Reset item order"];

/// The item menu, or the question one of its entries asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemPopup {
    /// [`ITEM_MENU`] with entry `sel` lit.
    Menu(usize),
    /// Drop: "Drop item.\nSpecify quantity." over a stack (menu FMG 78 11000), "Drop item" over
    /// one (11003). `n` starts at 1 and wraps (part 3 at 59:52: 01, down, 08 = all held, 07..);
    /// `ok` 0 lights OK, as DS1's number box opens.
    Drop { n: u32, ok: usize },
    /// Change Order: up and down carry the item within its tab ("Select a new spot for
    /// selected item", menu FMG 80 11003); A or B sets it down.
    Move,
    /// "Reset item order?" (menu FMG 78 11002); `ok` 1: CANCEL lit, as DS1's plain questions.
    Reset { ok: usize },
}

/// The shop's notice when the souls don't cover a price (menu FMG 78 30002).
pub const INSUFFICIENT_SOULS: &str = "Insufficient souls";

/// An open merchant menu (ShopLineupParam rows).
#[derive(Debug, Clone, PartialEq)]
pub struct ShopMenu {
    pub rows: Vec<crate::inventory::ShopRow>,
    pub sel: usize,
    /// A notice over the list ("Insufficient souls") until A or B.
    pub note: Option<&'static str>,
    /// "Purchase for N souls?" asked for the selected row, the cursor on OK (0) or CANCEL (1).
    /// It opens on CANCEL, as DS1's (part 3, 24:32 and 24:45).
    pub ask: Option<usize>,
    /// How many the question is for: up and down change it between 1 and
    /// [`World::shop_max`], wrapping (DS1 at 24:51: 001, down, 175).
    pub qty: i64,
}

/// Open equipment menu: the cursor on DS1's grid ([`crate::equip::GRID`] row, column), the
/// equipment slot under it, and once a slot is chosen the items that fit it with the selected
/// one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EquipMenu {
    pub cell: (usize, usize),
    pub slot: usize,
    pub pick: Option<(Vec<i64>, usize)>,
    /// The item list's Toggle Display (X): 0 the list, 1 the selected item's figures, 2 its
    /// description (the reference shots 02, 03, 04). Usable items and rings have no figures page.
    pub view: u8,
}

impl EquipMenu {
    /// The cell under the cursor.
    pub fn at(&self) -> crate::equip::Cell {
        let row = crate::equip::GRID[self.cell.0.min(2)];
        row[self.cell.1.min(row.len() - 1)]
    }
}

/// DS1's Start menu: the four icons of menu.drb R00 (menu FMG 70: 110000 Inventory, 110001
/// Equipment, 110003 Status, 110006 System), chosen left/right. Gestures (127200) have their
/// own button, as Select in DS1.
pub const START_ENTRIES: [&str; 4] = ["Inventory", "Equipment", "Status", "System"];
/// The System page (Quit Game is menu FMG 115002).
pub const SYSTEM_ENTRIES: [&str; 1] = ["Quit Game"];

/// Open Start menu: the selected entry and the page shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StartMenu {
    pub sel: usize,
    pub page: StartPage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartPage {
    #[default]
    Top,
    /// The gesture list with its selected row ([`crate::actor::GESTURE_CLIPS`]).
    Gestures(usize),
    /// Read-only attributes.
    Status,
    /// System: Quit Game, with its selected row ([`SYSTEM_ENTRIES`]).
    System(usize),
}

/// Who a SpEffect is applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectTarget {
    Hero,
    Npc(usize),
}

/// `OPENDS_AI_TRACE`: log Lua brain command changes.
fn ai_trace() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var("OPENDS_AI_TRACE").is_ok())
}

/// Characters in the world: the third-person hero and animated NPCs.
pub struct World {
    pub hero: Option<(usize, Hero)>,
    pub hero_skin: Vec<Affine>,
    /// The hero's display masks: what his armour leaves shown ([`crate::character::armour_hidden`],
    /// set by [`World::apply_equipment`]): a closed helm hides his face and hair.
    pub hero_mask: u64,
    pub npcs: Vec<Npc>,
    pub npc_skins: Vec<Vec<Affine>>,
    /// EMEVD WarpCharacterAndCopyFloor to a character's dummy poly, waiting for that dummy's
    /// position (the next skin): (who, onto whom, dummy, frames left). The cut tail lands
    /// where it came off (the gargoyle's dummy 130, the drake's 66).
    pub dummy_warps: Vec<(i64, i64, i16, u8)>,
    /// Animation sounds this tick: (character model index, sound type, id, where).
    pub sounds: Vec<(usize, i32, i32, [f32; 3])>,
    /// Blows landed this frame: their hit sound (an FEV event of `frpg_main`,
    /// [`combat::HitSound`]) and where.
    pub hit_sounds: Vec<(String, [f32; 3])>,
    pub cam_yaw: f32,
    pub cam_pitch: f32,
    pub anim_dist: f32,
    pub params: GameParams,
    /// Equipped right-hand weapon (EquipParamWeapon id) for player attacks.
    pub weapon: i64,
    pub spawn: ([f32; 3], f32),
    /// Attributes, level, souls/humanity and bloodstain.
    pub progress: crate::progress::Progress,
    /// Open bonfire level-up menu.
    pub level_menu: Option<crate::progress::LevelMenu>,
    /// The bonfire's own menu (Leave, Level Up, ...) while resting: the selected row.
    pub bonfire_menu: Option<usize>,
    /// The bonfire's Attune Magic screen (menu.drb C05): the row of the owned spells' list.
    pub attune_menu: Option<usize>,
    /// The goods the hero's item clip is using ([`crate::inventory::goods_action`]), until its
    /// TAE 65 (or the clip ends without it: a hit cut it short, nothing used).
    pub item_pending: Option<i64>,
    /// A Homeward Bone or Darksign warp to a bonfire in another map, for the map loader.
    pub warp_trip: Option<Home>,
    /// Dev mode's fast travel list (F5, [`crate::travel`]): the selected row.
    pub travel_menu: Option<usize>,
    /// A fast travel asked for: the bonfire to go to (taken by the player's map change).
    pub fast_travel: Option<crate::travel::BonfireSpot>,
    /// Resting at a bonfire (from sitting down until Leave): the menu's row to come back to.
    pub resting: Option<usize>,
    /// The camera's target height, smoothed ([`World::follow_camera`]).
    pub cam_y: Option<f32>,
    /// The camera's distance from that point, smoothed against walls ([`CAM_IN_LAG`]).
    pub cam_dist: Option<f32>,
    /// The camera row of the ground underfoot ([`World::set_lock_cam`]) and the field of view
    /// easing towards its own.
    pub cam: CamParam,
    pub cam_fovy: f32,
    /// The hero model's drawn height, eased the same way (stairs lift his body 0.2 m at a time;
    /// only the drawing glides, `hero_skin` shifted by it; the body stays where physics put it).
    pub draw_y: Option<f32>,
    /// The hero's feet last frame and their smoothed vertical speed: the drawn body rides
    /// the stairs' slope at this speed, so it doesn't trail behind on a long flight.
    draw_feet: Option<(f32, f32)>,
    /// Last position where the hero stood on ground (bloodstain drop point).
    pub last_ground: [f32; 3],
    pub deaths: u32,
    pub inventory: crate::inventory::Inventory,
    pub names: crate::inventory::ItemNames,
    pub rng: crate::inventory::Rng,
    /// Items dropped by killed enemies, waiting on the ground.
    pub drops: Vec<Drop>,
    /// Bullets in flight (Sen's arrow traps), and how many were ever fired.
    pub bullets: Vec<crate::bullet::Bullet>,
    pub bullets_fired: usize,
    /// An item discovery effect is worn (Covetous Gold Serpent Ring, Symbol of Avarice): +200.
    pub discovery_bonus: bool,
    /// FromSoft hit material per collider triangle (`Scene.hit_materials`, `u32::MAX` none):
    /// the ground's HitMtrlParam row (water, swamp). Empty: no ground effects.
    pub hit_materials: Vec<u32>,
    /// The hit material under the standing hero ([`ground_material`]).
    pub hero_ground: Option<u32>,
    /// How far the hero's model sinks into water or swamp now (m, eased; [`WADE_DEPTH`]).
    pub wade: f32,
    /// Time since the ground's chained effects were last applied ([`GROUND_EFFECT_PERIOD`]).
    ground_clock: f32,
    /// Open inventory menu (selected row).
    pub item_menu: Option<usize>,
    /// DS1's item menu over the inventory, or its question (A on an item).
    pub item_popup: Option<ItemPopup>,
    /// The inventory shows the selected item's details instead of the list.
    pub item_view: bool,
    /// The hero's class (CharaInitParam 3000 Warrior .. 3009 Deprived): events ask for it
    /// (`IfPlayersClass`: the Asylum's corpses hold that class's weapons).
    pub class: i32,
    /// The menus' status column (Toggle Status, Y): 0 attributes (menu.drb R02-03), 1 HP,
    /// stamina, load, attack and defence (R02-04), 2 poise, resistances, item discovery and
    /// attunement (R02-00).
    pub status_page: u8,
    /// The hero's defences before armour ([`crate::progress::base_defences`]).
    pub base_def: [f32; 4],
    /// The armour's status resistances (added to [`crate::progress::base_resist`]), and the
    /// attributes and humanity the hero's resistances were last worked out for.
    pub armour_resist: [f32; 4],
    resist_for: Option<([i64; 8], i64)>,
    pub breakables: Vec<crate::dynamic::Breakable>,
    /// Breakables broken since the caller last drained this (collision to remove).
    pub broken: Vec<usize>,
    /// Locked-on NPC index.
    pub lock: Option<usize>,
    /// Victim of the hero's current backstab/riposte.
    pub throw_target: Option<usize>,
    /// The map's Lua AI scripts (NPCs with a brain use them while fighting).
    pub ai: Option<crate::aigoal::AiScripts>,
    /// Open merchant menu.
    pub shop: Option<ShopMenu>,
    /// Current map name (m10_01_00_00) and the last rested bonfire.
    pub map: String,
    pub home: Option<Home>,
    /// Deaths already checked by [`World::respawn_trip`].
    pub respawns_seen: u32,
    /// What the hero wields and wears; see [`World::apply_equipment`].
    pub equipment: crate::equip::Equipment,
    pub equip_menu: Option<EquipMenu>,
    /// Open Start menu (Start / Tab).
    pub start_menu: Option<StartMenu>,
    /// Behaviour judge of the first light attack (attack stamina cost per weapon).
    pub attack_judge: Option<i64>,
    /// The heavy attack's judge ([`heavy_judge`]).
    pub heavy_judge: Option<i64>,
    /// Equipment weight and equip load capacity.
    pub load: [f32; 2],
    /// Set when the equipment changed (the caller rebuilds the hero's model).
    pub equip_changed: bool,
}

impl World {
    pub fn new(params: GameParams, anim_dist: f32) -> World {
        World {
            hero: None,
            hero_skin: Vec::new(),
            hero_mask: u64::MAX,
            npcs: Vec::new(),
            npc_skins: Vec::new(),
            dummy_warps: Vec::new(),
            sounds: Vec::new(),
            hit_sounds: Vec::new(),
            cam_yaw: 0.0,
            cam_pitch: -0.25,
            anim_dist,
            params,
            weapon: -1,
            spawn: ([0.0; 3], 0.0),
            progress: Default::default(),
            level_menu: None,
            attune_menu: None,
            item_pending: None,
            warp_trip: None,
            bonfire_menu: None,
            travel_menu: None,
            fast_travel: None,
            resting: None,
            cam_y: None,
            cam_dist: None,
            cam: CamParam::DEFAULT,
            cam_fovy: CAM_FOVY,
            draw_y: None,
            draw_feet: None,
            last_ground: [0.0; 3],
            deaths: 0,
            inventory: Default::default(),
            names: Default::default(),
            rng: Default::default(),
            drops: Vec::new(),
            bullets: Vec::new(),
            bullets_fired: 0,
            discovery_bonus: false,
            hit_materials: Vec::new(),
            hero_ground: None,
            wade: 0.0,
            ground_clock: 0.0,
            item_menu: None,
            item_popup: None,
            item_view: false,
            status_page: 0,
            armour_resist: [0.0; 4],
            base_def: [0.0; 4],
            resist_for: None,
            class: crate::title::FIRST_CLASS,
            breakables: Vec::new(),
            broken: Vec::new(),
            lock: None,
            throw_target: None,
            ai: None,
            shop: None,
            map: String::new(),
            home: None,
            respawns_seen: 0,
            equipment: Default::default(),
            equip_menu: None,
            start_menu: None,
            attack_judge: None,
            heavy_judge: None,
            load: [0.0; 2],
            equip_changed: false,
        }
    }

    /// Adds an NPC and its initial skin.
    pub fn add_npc(&mut self, npc: Npc, chr: &Character) {
        let mut skin = actor::world_skin(chr, &npc.anim.pose(&chr.skeleton, &chr.anims.clips), &npc.model());
        npc.hide_parts(chr, &mut skin);
        self.npc_skins.push(skin);
        self.npcs.push(npc);
    }

    /// Model number of an NPC's character ("c2500" -> 2500) for ThrowParam.
    fn chr_id(chr: &Character) -> i64 {
        chr.name.trim_start_matches('c').get(..4).and_then(|s| s.parse().ok()).unwrap_or(-1)
    }

    fn lockable(&self, i: usize, p: [f32; 3], max: f32) -> Option<f32> {
        let n = &self.npcs[i];
        if n.dead() || !n.visible() || !n.animated || n.ally {
            return None;
        }
        let d = (0..3).map(|k| (n.pos[k] - p[k]).powi(2)).sum::<f32>().sqrt();
        (d < max).then_some(d)
    }

    /// Toggles lock-on: the closest character inside the camera cone (else the closest).
    pub fn toggle_lock(&mut self) {
        let Some((_, h)) = &self.hero else { return };
        if self.lock.take().is_some() {
            crate::logln!("lock-on released");
            return;
        }
        let p = h.body.pos;
        let score = |i: usize| -> Option<f32> {
            let d = self.lockable(i, p, self.cam.lock)?;
            let n = &self.npcs[i];
            let ang = actor::wrap_angle((n.pos[0] - p[0]).atan2(n.pos[2] - p[2]) - self.cam_yaw).abs();
            Some(d + if ang < LOCK_CONE { 0.0 } else { 100.0 } + if n.stats.hostile { 0.0 } else { 50.0 })
        };
        self.lock = (0..self.npcs.len()).filter_map(|i| score(i).map(|s| (i, s))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
        if let Some(i) = self.lock {
            crate::logln!("locked on {}", self.npcs[i].name);
        }
    }

    /// Starts a backstab/riposte if an NPC is in a ThrowParam position. Returns true if so.
    fn try_throw(&mut self, chars: &[&Character]) -> bool {
        let Some((_, h)) = &self.hero else { return false };
        if !h.can_act() {
            return false;
        }
        let (hp, hf) = (h.body.pos, h.facing);
        for (i, n) in self.npcs.iter().enumerate() {
            if n.dead() || !n.enabled || !n.animated || n.state == actor::AiState::Thrown {
                continue;
            }
            let chr = chars[n.chr];
            let riposte = n.riposte_open(chr);
            let Some(t) = combat::throw_for(&self.params, Self::chr_id(chr), riposte) else { continue };
            // The hero turns to the victim; for backstabs the victim must face away.
            let to = (n.pos[0] - hp[0]).atan2(n.pos[2] - hp[2]);
            if !t.reachable(hp, hf, n.pos, n.facing) && !(riposte && t.reachable(hp, to, n.pos, n.facing)) {
                let d = ((n.pos[0] - hp[0]).powi(2) + (n.pos[2] - hp[2]).powi(2)).sqrt();
                if d < t.dist + 0.5 {
                    crate::logln!("no throw on {}: dist {d:.2}, facing diff {:.0} deg, to-target {:.0} deg", n.name, actor::wrap_angle(n.facing - hf).to_degrees(), actor::wrap_angle(to - hf).to_degrees());
                }
                continue;
            }
            let Some((_, h)) = &mut self.hero else { return false };
            if !h.start_throw(riposte, to) {
                continue;
            }
            let (s, c) = to.sin_cos();
            let vp = [hp[0] + s * THROW_GAP, n.pos[1], hp[2] + c * THROW_GAP];
            let vf = if riposte { actor::wrap_angle(to + std::f32::consts::PI) } else { to };
            let n = &mut self.npcs[i];
            n.thrown(riposte, vp, vf);
            crate::logln!("{} {}", if riposte { "riposte" } else { "backstab" }, n.name);
            self.throw_target = Some(i);
            return true;
        }
        false
    }

    pub fn tick(&mut self, c: Controls, dt: f32, chars: &[&Character], col: &Collider) {
        // The last tick's sounds were played (or nobody listens).
        self.sounds.clear();
        self.tick_inner(c, dt, chars, col);
        self.follow_camera(dt);
        self.follow_walls(dt, col);
    }

    /// Standing on ground whose camera is LockCamParam row `row` (-1 the default): the camera
    /// eases to its distance, height and field of view.
    pub fn set_lock_cam(&mut self, row: i16) {
        if row != self.cam.row {
            self.cam = CamParam::row(&self.params, row);
            crate::logln!("camera: LockCamParam {row} ({:.1} m, {:.2} m, {:.0} deg)", self.cam.dist, self.cam.height, self.cam.fovy.to_degrees());
        }
    }

    /// The camera's distance eases towards the free distance along its own view ([`CAM_IN_LAG`]).
    pub fn follow_walls(&mut self, dt: f32, col: &Collider) {
        self.cam_fovy += (self.cam.fovy - self.cam_fovy) * (1.0 - (-dt / CAM_FOV_LAG).exp());
        let dir = crate::math::dir_from_angles(self.cam_yaw, self.cam_pitch);
        let Some(free) = self.cam_target().map(|t| cam_free(col, t, dir, self.cam.dist)) else {
            self.cam_dist = None;
            return;
        };
        let d = self.cam_dist.map_or(free, |d| {
            let lag = if free < d { CAM_IN_LAG } else { CAM_OUT_LAG };
            d + (free - d) * (1.0 - (-dt / lag).exp())
        });
        self.cam_dist = Some(d.min(free + CAM_WALL_GRACE));
    }

    /// The point the camera looks at: above the hero's feet, its height smoothed.
    fn cam_target(&self) -> Option<[f32; 3]> {
        let p = self.hero.as_ref()?.1.body.pos;
        Some([p[0], self.cam_y.unwrap_or(p[1] + self.cam.height), p[2]])
    }

    /// The camera's height eases towards the hero's (see [`CAM_Y_LAG`]).
    pub fn follow_camera(&mut self, dt: f32) {
        let Some((_, h)) = &self.hero else {
            self.cam_y = None;
            self.draw_y = None;
            self.draw_feet = None;
            return;
        };
        let ease = |cur: Option<f32>, target: f32, lag: f32, max: f32| {
            let y = cur.map_or(target, |y| y + (target - y) * (1.0 - (-dt / lag).exp()));
            y.clamp(target - max, target + max)
        };
        let target = h.body.pos[1] + self.cam.height;
        self.cam_y = Some(ease(self.cam_y, target, CAM_Y_LAG, CAM_Y_MAX_LAG));
        // The drawn body glides over steps (a step down leaves him in the air for a frame or
        // two); after a real fall, on ladders and through warps it follows at once.
        let feet = h.body.pos[1];
        let glide = h.air < 0.2 && h.body.climbing.is_none() && self.draw_y.is_some_and(|y| (y - feet).abs() < 1.0);
        let vy = match self.draw_feet {
            Some((last, vy)) if glide && dt > 0.0 => vy + ((feet - last) / dt - vy) * (1.0 - (-dt / DRAW_VY_LAG).exp()),
            _ => 0.0,
        };
        self.draw_feet = Some((feet, vy));
        let y = if glide { ease(self.draw_y.map(|y| y + vy * dt), feet, DRAW_Y_LAG, DRAW_Y_MAX_LAG) } else { feet };
        self.draw_y = Some(y);
        let dy = y - feet;
        if dy != 0.0 {
            for m in &mut self.hero_skin {
                m[1][3] += dy;
            }
        }
    }

    fn tick_inner(&mut self, c: Controls, dt: f32, chars: &[&Character], col: &Collider) {
        // Levelling, humanity gained or lost: the resistances follow.
        self.refresh_resist();
        let mut c = c;
        if c.lock {
            self.toggle_lock();
        }
        let hp = self.hero.as_ref().map(|(_, h)| h.body.pos);
        if let (Some(i), Some(p)) = (self.lock, hp) {
            // [?] The break range scales with the camera's lock-on range (DS1's is unknown).
            if self.lockable(i, p, LOCK_BREAK * self.cam.lock / LOCK_DIST).is_none() {
                crate::logln!("lock-on lost");
                self.lock = None;
            } else {
                // The camera swings behind the hero towards the target.
                let t = self.npcs[i].pos;
                let want = (t[0] - p[0]).atan2(t[2] - p[2]);
                self.cam_yaw = actor::wrap_angle(self.cam_yaw + actor::wrap_angle(want - self.cam_yaw) * (6.0 * dt).min(1.0));
            }
        }
        if c.attack && self.try_throw(chars) {
            c.attack = false;
        }
        if let Some((_, h)) = &self.hero {
            if c.interact && !h.dead() && self.progress.retrieve(h.body.pos).is_some() {
                c.interact = false;
            }
        }
        // The item button uses the quick item: the Estus Flask, a throw or a warp with its own
        // clip, the rest at once.
        let quick = self.quick_item();
        if c.use_item && quick != crate::equip::ESTUS {
            c.use_item = false;
            if self.hero.as_ref().is_some_and(|(_, h)| h.free()) {
                self.start_using(quick);
            }
        }
        // A bow or crossbow with nothing to shoot doesn't draw.
        if c.attack && self.ranged_ammo(0) == Some(None) {
            crate::logln!("hero: no arrows or bolts for the right hand");
            c.attack = false;
        }
        if c.guard && self.ranged_ammo(1) == Some(None) {
            c.guard = false;
        }
        let lock_pos = self.lock.map(|i| self.npcs[i].pos);
        // Fewer slots than the attuned spells take (a Seance ring off): the last ones go.
        let slots = self.attune_slots();
        for id in self.equipment.fit_spells(&self.params, slots) {
            crate::logln!("spell {id} removed: attunement slots lost");
        }
        let ready = [self.cast_ready(0), self.cast_ready(1)];
        let mut centre = None;
        if let Some((ci, hero)) = &mut self.hero {
            hero.lock_on = lock_pos;
            hero.cast = ready.map(|r| r.and_then(|ids| ids.iter().find_map(|&i| hero.clips.casts.iter().find(|c| c.0 == i).map(|c| c.1))));
            if hero.action != actor::Action::Throw {
                self.throw_target = None;
            }
            hero.update(Controls { cam_yaw: self.cam_yaw, ..c }, dt, col, chars[*ci]);
            let at = hero.body.pos;
            self.sounds.extend(hero.sounds.drain(..).map(|(k, id)| (*ci, k, id, at)));
            hero.tick_effects(dt);
            // The ground's effects (water slows, the swamp poisons) and the wading depth.
            let ground = if hero.body.grounded && !hero.dead() { ground_material(col, &self.hit_materials, hero.body.pos) } else { None };
            self.ground_clock += dt;
            let chain_due = self.ground_clock >= GROUND_EFFECT_PERIOD;
            if chain_due {
                self.ground_clock = 0.0;
            }
            for id in ground.map(|m| ground_effects(&self.params, m)).unwrap_or_default() {
                let Some(def) = crate::speffect::Def::load(&self.params, id) else { continue };
                // Chained effects only once run out (renewing them would stop the chain).
                if def.replace == 0 || (chain_due && !hero.effects.has(id)) {
                    hero.ground_effect(&def);
                }
            }
            for id in hero.effects.take_replacements() {
                if let Some(def) = crate::speffect::Def::load(&self.params, id) {
                    hero.apply_effect(&def);
                }
            }
            // Effects that attack their bearer: lava's 4030/4031 burn with 250 and 30 fire
            // every 0.5 s (the Orange Charred Ring's 2210 keeps the 250 out), against his
            // fire defence, without a flinch.
            for b in hero.effects.take_behaviors() {
                if let Some(atk) = combat::effect_attack(&self.params, b) {
                    let dmg = combat::hit_damage(&atk, hero.def, hero.def_elem) * hero.effects.mods().dmg_cut;
                    crate::logln!("hero: behaviour {b} burns for {dmg:.0}");
                    hero.effect_damage(dmg);
                }
            }
            let depth = if ground.is_some_and(|m| ground_floats(&self.params, m)) { WADE_DEPTH } else { 0.0 };
            self.wade += (depth - self.wade).clamp(-WADE_RATE * dt, WADE_RATE * dt);
            if ground != self.hero_ground {
                crate::logln!("hero: ground material {ground:?}");
                self.hero_ground = ground;
            }
            centre = Some(hero.body.pos);
            if hero.body.grounded && !hero.dead() {
                self.last_ground = hero.body.pos;
            }
        }
        let seen = self.hero.as_ref().filter(|(_, h)| !h.dead()).map(|(_, h)| (h.body.pos, h.facing, h.hp / h.max_hp.max(1.0)));
        // Who each NPC faces: an enemy the nearer of the hero and his phantoms, a phantom the
        // nearest enemy about (else it follows the hero: its home).
        let focus = self.focus(seen);
        if let Some((p, _, _)) = seen {
            for n in self.npcs.iter_mut().filter(|n| n.ally) {
                n.lead = Some(p);
            }
        }
        if let Some(ai) = &mut self.ai {
            for (n, f) in self.npcs.iter_mut().zip(&focus) {
                let s = n.sense(*f);
                let name = &n.name;
                let Some(b) = &mut n.brain else { continue };
                let fighting = n.ai && n.enabled && f.is_some() && matches!(n.state, actor::AiState::Chase | actor::AiState::Attack | actor::AiState::Stagger);
                if !fighting {
                    if b.active() {
                        b.clear();
                    }
                    n.cmd = None;
                    continue;
                }
                let cmd = ai.tick(b, s, dt);
                if ai_trace() && n.cmd.map(|c| std::mem::discriminant(&c)) != Some(std::mem::discriminant(&cmd)) {
                    crate::logln!("{name}: ai {cmd:?}");
                }
                n.cmd = Some(cmd);
                n.damaged = false;
                n.act_missing = false;
            }
        }
        let mut active = vec![false; self.npcs.len()];
        for ((n, on), f) in self.npcs.iter_mut().zip(&mut active).zip(&focus) {
            let far = centre.is_some_and(|p| (0..3).map(|k| (n.pos[k] - p[k]).powi(2)).sum::<f32>() > self.anim_dist * self.anim_dist);
            if !n.animated || (far && !n.engaged()) || !n.visible() {
                continue;
            }
            *on = true;
            n.update(dt, f.map(|f| f.0).filter(|_| n.ai), col, chars[n.chr]);
            let (chr, at) = (n.chr, n.pos);
            self.sounds.extend(n.sounds.drain(..).map(|(k, id)| (chr, k, id, at)));
            for id in std::mem::take(&mut n.tae_effects) {
                if let Some(def) = crate::speffect::Def::load(&self.params, id) {
                    n.effects.apply(&def, n.stats.max_hp);
                }
            }
            n.sync_anim_offset();
        }
        self.separate(&active, col);
        for n in &mut self.npcs {
            let mut died = n.enabled && n.tick_effects(dt);
            // NPCs get no ground effects, so no burns to take.
            n.effects.take_behaviors();
            for id in n.effects.take_replacements() {
                if let Some(def) = crate::speffect::Def::load(&self.params, id) {
                    died |= n.apply_effect(&def).1;
                }
            }
            if died {
                reward_kill(&self.params, &mut self.progress, &mut self.rng, &mut self.drops, n, self.discovery_bonus);
            }
        }
        // Phantoms rise when summoned and fade away when they leave.
        for n in self.npcs.iter_mut().filter(|n| n.ally && !n.dead()) {
            if n.leaving {
                n.opacity -= actor::PHANTOM_OPACITY * dt / PHANTOM_FADE;
                if n.opacity <= 0.0 {
                    (n.opacity, n.enabled, n.ally, n.leaving) = (0.0, false, false, false);
                }
            } else {
                n.opacity = (n.opacity + actor::PHANTOM_OPACITY * dt / PHANTOM_FADE).min(actor::PHANTOM_OPACITY);
            }
        }
        if let Some((ci, hero)) = &self.hero {
            let chr = chars[*ci];
            let pose = hero.pose(chr);
            chr.left_on_back.set(hero.two_handed);
            self.hero_skin = actor::world_skin(chr, &pose, &hero.model());
            hero.hide_parts(chr, &mut self.hero_skin);
            // Wading: the legs go under the water's surface ([`WADE_DEPTH`]).
            if self.wade > 0.0 {
                for m in &mut self.hero_skin {
                    m[1][3] -= self.wade;
                }
            }
        }
        for ((n, skin), _) in self.npcs.iter_mut().zip(&mut self.npc_skins).zip(&active).filter(|(_, on)| **on) {
            let chr = chars[n.chr];
            let pose = n.anim.pose(&chr.skeleton, &chr.anims.clips);
            *skin = actor::world_skin(chr, &pose, &n.model());
            n.hide_parts(chr, skin);
            if !n.dummy_req.is_empty() {
                n.dummy_pos = n.dummy_req.iter().filter_map(|&id| chr.dummy(id, skin).map(|p| (id, p))).collect();
            }
            n.tail.clear();
            if n.tail_part().is_some() {
                let (world, model) = (crate::anim::world_pose(&chr.skeleton, &pose), n.model());
                n.tail = chr.tail_bones().iter().filter_map(|&b| world.get(b)).map(|w| crate::flver::affine_point(&model, [w[0][3], w[1][3], w[2][3]])).collect();
            }
        }
        self.land_dummy_warps();
        self.fire_shots(chars, &focus);
        self.release_npc_spells(chars, &focus);
        self.release_spell(chars);
        self.release_shot(chars);
        self.release_item(chars);
        self.resolve_hits(chars);
        self.tick_bullets(dt, col);
        for b in &mut self.breakables {
            b.update(dt);
        }
        self.respawn_if_dead();
    }

    /// The bullets the NPCs' clips fired this frame (TAE 2): BehaviorParam (refType 1) ->
    /// BulletParam -> AtkParam_Npc, leaving from the event's dummy poly towards the chest of
    /// what the NPC faces if that's within the bullet's `lockShootLimitAng` of its facing, else
    /// straight ahead (the Titanite Demon's lightning bolt, the drake's fire, an archer's
    /// arrow). Human NPCs cast as the hero does
    /// ([`World::release_npc_spells`]).
    fn fire_shots(&mut self, chars: &[&Character], focus: &[Option<([f32; 3], f32, f32)>]) {
        for i in 0..self.npcs.len() {
            if self.npcs[i].shots.is_empty() {
                continue;
            }
            let shots = std::mem::take(&mut self.npcs[i].shots);
            let n = &self.npcs[i];
            if n.ally || n.human.is_some() || !n.enabled {
                continue;
            }
            let chr = chars[n.chr];
            for (dummy, judge) in shots {
                let Some(def) = combat::npc_behavior(&self.params, n.stats.variation, judge as i64).and_then(|b| crate::bullet::def(&self.params, b)) else {
                    crate::logln!("{}: no bullet for judge {judge}", n.name);
                    continue;
                };
                let from = chr.dummy(dummy, &self.npc_skins[i]).unwrap_or([n.pos[0], n.pos[1] + n.stats.height * 0.7, n.pos[2]]);
                let target = focus.get(i).copied().flatten().map(|(t, _, _)| [t[0], t[1] + 1.0, t[2]]);
                let dir = crate::bullet::aim_at(from, n.facing, target, def.lock_angle);
                let at_hero = target.is_some() && self.hero.as_ref().zip(focus.get(i).copied().flatten()).is_some_and(|((_, h), (t, _, _))| t == h.body.pos);
                crate::logln!("{}: bullet {} (judge {judge}) from dummy {dummy} at {from:?}", n.name, def.id);
                let mut b = crate::bullet::Bullet::new(def, from, dir, i64::from(n.entity));
                b.target = at_hero.then_some(crate::bullet::Target::Hero);
                self.bullets.push(b);
            }
        }
    }

    /// Human NPCs' spells leaving their hand (their cast clip's TAE 64, [`actor::Human`]): the
    /// first spell's MagicParam row, like the hero's ([`World::release_spell`]): `refCategory` 2
    /// puts SpEffect `refId` on the caster, else BulletParam `refId` flies from its right hand at
    /// what it fights. Its damage is AtkParam_Pc's (Solaire's Lightning Spear 15500 -> bullet
    /// 9000 -> 270 lightning: AtkParam_Npc has no row 16000) times the weapon in hand's Magic
    /// Adjust / 100 and its attack modifiers (Solaire's summon doping x1.15). A phantom's hits
    /// the enemies, an enemy's the hero.
    fn release_npc_spells(&mut self, chars: &[&Character], focus: &[Option<([f32; 3], f32, f32)>]) {
        for i in 0..self.npcs.len() {
            let n = &mut self.npcs[i];
            let Some(h) = n.human.as_mut().filter(|h| h.cast_fired) else { continue };
            h.cast_fired = false;
            let (weapon, attrs, spell) = (h.weapon(), h.attrs, h.spells.first().copied());
            let Some(r) = spell.and_then(|id| self.params.resolve("Magic", id)) else { continue };
            let (cat, ref_id) = (self.params.int("Magic", r, "refCategory").unwrap_or(1), self.params.int("Magic", r, "refId").unwrap_or(-1));
            if !n.enabled || n.dead() {
                continue;
            }
            crate::logln!("{}: casts spell {:?} ({cat}/{ref_id}) with {weapon}", n.name, spell);
            if cat == 2 {
                if let Some(def) = crate::speffect::Def::load(&self.params, ref_id) {
                    n.apply_effect(&def);
                }
                continue;
            }
            let scale = combat::magic_adjust(&self.params, weapon, &attrs) / 100.0 * n.effects.mods().atk_rate;
            let Some(def) = crate::bullet::by_id(&self.params, ref_id, true, scale) else { continue };
            let chr = chars[n.chr];
            let pose = n.anim.pose(&chr.skeleton, &chr.anims.clips);
            let world = crate::anim::world_pose(&chr.skeleton, &pose);
            let model = n.model();
            let from = chr.skeleton.bones.iter().position(|b| b == "R_Weapon").and_then(|b| world.get(b)).map(|w| crate::flver::affine_point(&model, [w[0][3], w[1][3], w[2][3]])).unwrap_or([n.pos[0], n.pos[1] + 1.3, n.pos[2]]);
            let aim = focus.get(i).copied().flatten().map(|(t, _, _)| t);
            let (ally, facing, entity) = (n.ally, n.facing, n.entity);
            // What it fights: for a phantom, the enemy nearest that point.
            let target = if ally {
                aim.and_then(|t| {
                    let d2 = |p: [f32; 3]| (0..3).map(|k| (p[k] - t[k]).powi(2)).sum::<f32>();
                    (0..self.npcs.len()).filter(|&j| j != i && !self.npcs[j].ally && self.npcs[j].enabled && !self.npcs[j].dead()).min_by(|&a, &b| d2(self.npcs[a].pos).total_cmp(&d2(self.npcs[b].pos)))
                })
            } else {
                None
            };
            let at = match target {
                Some(j) => Some([self.npcs[j].pos[0], self.npcs[j].pos[1] + self.npcs[j].stats.height * 0.6, self.npcs[j].pos[2]]),
                None => aim.map(|t| [t[0], t[1] + 1.0, t[2]]),
            };
            let dir = crate::bullet::aim_at(from, facing, at, def.lock_angle.max(30.0));
            crate::logln!("{}: bullet {} ({:?}) at {:?}", self.npcs[i].name, def.id, def.attack.elem, target);
            for mut b in crate::bullet::volley(&def, from, dir, i64::from(entity), false) {
                b.from_hero = ally;
                b.target = match target {
                    Some(j) => Some(crate::bullet::Target::Npc(j)),
                    None if !ally && aim.is_some() => Some(crate::bullet::Target::Hero),
                    None => None,
                };
                self.bullets.push(b);
            }
        }
    }

    /// EMEVD SetCharacterAiId: NPC `i` thinks with NpcThinkParam row `think` from now on, its
    /// senses and distances, and the Lua brain of the row's battle goal (none: the built-in
    /// chase and swing).
    pub fn set_ai_id(&mut self, i: usize, think: i64) {
        let Some(n) = self.npcs.get_mut(i) else { return };
        combat::apply_think(&self.params, think, &mut n.stats);
        n.brain = self.ai.as_ref().and_then(|ai| ai.brain(n.stats.battle_goal));
        crate::logln!("{}: AI {think} (battle goal {}, brain {})", n.name, n.stats.battle_goal, n.brain.is_some());
    }

    /// Attunement slots: by Attunement ([`crate::progress::attunement_slots`]) plus the worn
    /// Seance rings' ([`crate::equip::ring_slots`]).
    pub fn attune_slots(&self) -> usize {
        crate::progress::attunement_slots(self.progress.attrs[1]) + crate::equip::ring_slots(&self.params, &self.equipment)
    }

    /// The Attune Magic screen's A on spell `id`: attunes another copy while copies carried
    /// and slots allow, else takes its copies out (one copy: in, out). Ok(true) attuned,
    /// Ok(false) removed.
    pub fn attune_toggle(&mut self, id: i64) -> Result<bool, crate::equip::AttuneError> {
        use crate::equip::AttuneError;
        let slots = self.attune_slots();
        let copies = self.inventory.count(crate::inventory::ItemKind::Goods, id);
        let k = match self.equipment.attune(&self.params, id, slots, copies) {
            Err(AttuneError::Attuned | AttuneError::NoRoom) if self.equipment.unattune(id) => {
                crate::logln!("spell {id} removed from its slots");
                return Ok(false);
            }
            r => r?,
        };
        crate::logln!("spell {id} attuned (entry {k}, {} of {slots} slots)", self.equipment.slots_used(&self.params));
        Ok(true)
    }

    /// The cast clips (right-hand set first) for the attuned spell if `hand` (0 right, 1 left)
    /// can cast it now: it holds the spell's catalyst, talisman or flame (the left one not
    /// while two-handing), a cast is left and the hero has the INT and Faith it asks for. The
    /// clip is a00_6500 / 6400 + the spell's `refType`, else the other hand's, else the plain
    /// cast.
    pub fn cast_ready(&self, hand: usize) -> Option<[u32; 3]> {
        let (k, id) = self.equipment.current_spell()?;
        if self.equipment.casts.get(k).copied().unwrap_or(0) == 0 || (hand == 1 && self.hero.as_ref().is_some_and(|(_, h)| h.two_handed)) {
            return None;
        }
        let w = self.equipment.ids[if hand == 0 { crate::equip::RIGHT } else { crate::equip::LEFT }];
        if !crate::equip::casts_with(&self.params, w, id) {
            return None;
        }
        let r = self.params.resolve("Magic", id)?;
        let need = |f: &str| self.params.int("Magic", r, f).unwrap_or(0);
        if need("requirementIntellect") > self.progress.attrs[6] || need("requirementFaith") > self.progress.attrs[7] {
            return None;
        }
        let t = need("refType").clamp(0, 29) as u32;
        let (own, other) = (actor::CAST_CLIPS[hand], actor::CAST_CLIPS[1 - hand]);
        Some([own + t, other + t, own])
    }

    /// The hero's spell leaves his hand (his cast clip's TAE 64): a cast is spent and the spell
    /// works. MagicParam `refCategory` 2 puts SpEffect `refId` on him (Heal: 300 HP); else
    /// BulletParam `refId` flies from the hand at the locked-on enemy (if within its aim
    /// angle, else straight ahead), its AtkParam_Pc damage times the hand's Magic Adjust / 100
    /// (Soul Arrow: 110 magic x 1.09 with the Sorcerer's Catalyst at 10 INT).
    fn release_spell(&mut self, chars: &[&Character]) {
        let Some((ci, h)) = &mut self.hero else { return };
        let Some(hand) = h.cast_fired.take() else { return };
        let (ci, pos, facing) = (*ci, h.body.pos, h.facing);
        let chr = chars[ci];
        let bone = if hand == 0 { "R_Weapon" } else { "L_Weapon" };
        let pose = h.pose(chr);
        let model = h.model();
        let world = crate::anim::world_pose(&chr.skeleton, &pose);
        let from = chr.skeleton.bones.iter().position(|b| b == bone).and_then(|b| world.get(b)).map(|w| crate::flver::affine_point(&model, [w[0][3], w[1][3], w[2][3]])).unwrap_or([pos[0], pos[1] + 1.3, pos[2]]);
        let Some((k, id)) = self.equipment.current_spell() else { return };
        let Some(r) = self.params.resolve("Magic", id) else { return };
        self.equipment.casts[k] = self.equipment.casts[k].saturating_sub(1);
        let (cat, ref_id) = (self.params.int("Magic", r, "refCategory").unwrap_or(1), self.params.int("Magic", r, "refId").unwrap_or(-1));
        crate::logln!("hero: casts spell {id} ({cat}/{ref_id}), {} left", self.equipment.casts[k]);
        if cat == 2 {
            if let (Some(def), Some((_, h))) = (crate::speffect::Def::load(&self.params, ref_id), self.hero.as_mut()) {
                h.apply_effect(&def);
            }
            return;
        }
        let w = self.equipment.ids[if hand == 0 { crate::equip::RIGHT } else { crate::equip::LEFT }];
        let scale = combat::magic_adjust(&self.params, w, &self.progress.attrs) / 100.0;
        let Some(def) = crate::bullet::by_id(&self.params, ref_id, true, scale) else {
            crate::logln!("hero: spell {id} has no bullet {ref_id}");
            return;
        };
        let target = self.lock.filter(|&i| !self.npcs[i].dead()).map(|i| (i, self.npcs[i].pos, self.npcs[i].stats.height));
        let dir = crate::bullet::aim_at(from, facing, target.map(|(_, p, ht)| [p[0], p[1] + ht * 0.6, p[2]]), def.lock_angle.max(30.0));
        for mut b in crate::bullet::volley(&def, from, dir, -1, false) {
            b.from_hero = true;
            b.target = target.map(|t| crate::bullet::Target::Npc(t.0));
            self.bullets.push(b);
        }
    }

    /// The ammunition `hand`'s weapon shoots: None for a weapon that isn't a bow or crossbow;
    /// Some(None) with none left. A bow takes the first arrow slot that still has arrows in
    /// the inventory, then the second; a crossbow its bolt slots.
    pub fn ranged_ammo(&self, hand: usize) -> Option<Option<i64>> {
        use crate::inventory::ItemKind;
        let w = self.equipment.ids[if hand == 0 { crate::equip::RIGHT } else { crate::equip::LEFT }];
        let row = self.params.resolve("EquipParamWeapon", w)?;
        let is = |k: &str| self.params.int("EquipParamWeapon", row, k) == Some(1);
        let slots = if is("arrowSlotEquipable") {
            [0, 1]
        } else if is("boltSlotEquipable") {
            [2, 3]
        } else {
            return None;
        };
        Some(slots.into_iter().map(|k| self.equipment.ammo[k]).find(|&id| id > 0 && self.inventory.count(ItemKind::Weapon, id) > 0))
    }

    /// The hero's bow or crossbow shot leaves (its clip's TAE [`actor::SHOT_EVENT`]): one
    /// arrow or bolt is spent and flies from the bow hand ([`combat::shot`]) at the locked-on
    /// enemy if within 30 degrees of his facing, else straight ahead.
    fn release_shot(&mut self, chars: &[&Character]) {
        use crate::inventory::ItemKind;
        let Some((ci, h)) = &mut self.hero else { return };
        let Some((judge, hand)) = h.shot_fired.take() else { return };
        let (ci, pos, facing, two) = (*ci, h.body.pos, h.facing, h.two_handed);
        // Two-handed, the bow is in the left hand and the right draws the string.
        let bone = if hand == 1 || two { "L_Weapon" } else { "R_Weapon" };
        let chr = chars[ci];
        let pose = h.pose(chr);
        let model = h.model();
        let world = crate::anim::world_pose(&chr.skeleton, &pose);
        let from = chr.skeleton.bones.iter().position(|b| b == bone).and_then(|b| world.get(b)).map(|w| crate::flver::affine_point(&model, [w[0][3], w[1][3], w[2][3]])).unwrap_or([pos[0], pos[1] + 1.4, pos[2]]);
        let w = self.equipment.ids[if hand == 0 { crate::equip::RIGHT } else { crate::equip::LEFT }];
        let Some(Some(ammo)) = self.ranged_ammo(hand) else {
            crate::logln!("hero: shot (judge {judge}) with nothing to shoot");
            return;
        };
        let attrs = if two { combat::two_handed_attrs(&self.progress.attrs) } else { self.progress.attrs };
        let Some(def) = combat::shot(&self.params, w, ammo, judge as i64, &attrs) else {
            crate::logln!("hero: no shot for weapon {w}, ammo {ammo}, judge {judge}");
            return;
        };
        self.inventory.remove(ItemKind::Weapon, ammo, 1);
        crate::logln!("hero: shoots {ammo} (bullet {}, {:.0} phys {:?}), {} left", def.id, def.attack.phys, def.attack.elem, self.inventory.count(ItemKind::Weapon, ammo));
        let target = self.lock.filter(|&i| !self.npcs[i].dead()).map(|i| (i, self.npcs[i].pos, self.npcs[i].stats.height));
        let dir = crate::bullet::aim_at(from, facing, target.map(|(_, p, ht)| [p[0], p[1] + ht * 0.6, p[2]]), def.lock_angle.max(30.0));
        for mut b in crate::bullet::volley(&def, from, dir, -1, false) {
            b.from_hero = true;
            b.target = target.map(|t| crate::bullet::Target::Npc(t.0));
            self.bullets.push(b);
        }
    }

    /// The hero's item clip reached its TAE 65: the knife or bomb leaves his right hand (at the
    /// locked-on enemy within its aim angle), or the Homeward Bone / Darksign takes him home.
    /// Spent if the goods are consumed (the Darksign isn't).
    fn release_item(&mut self, chars: &[&Character]) {
        use crate::inventory::{GoodsAction, ItemKind};
        let Some((ci, h)) = &mut self.hero else { return };
        if !std::mem::take(&mut h.item_fired) {
            if h.action != actor::Action::Item {
                self.item_pending = None;
            }
            return;
        }
        let Some(id) = self.item_pending.take() else { return };
        let Some((_, action)) = crate::inventory::goods_action(&self.params, id) else { return };
        let (ci, pos, facing) = (*ci, h.body.pos, h.facing);
        match action {
            GoodsAction::Throw(bullet) => {
                let chr = chars[ci];
                let pose = h.pose(chr);
                let model = h.model();
                let world = crate::anim::world_pose(&chr.skeleton, &pose);
                let from = chr.skeleton.bones.iter().position(|b| b == "R_Weapon").and_then(|b| world.get(b)).map(|w| crate::flver::affine_point(&model, [w[0][3], w[1][3], w[2][3]])).unwrap_or([pos[0], pos[1] + 1.5, pos[2]]);
                let Some(def) = crate::bullet::by_id(&self.params, bullet, true, 1.0) else { return };
                // The Dung Pie's toxic on the thrower too.
                if let Some(sp) = crate::speffect::Def::load(&self.params, def.shooter_effect) {
                    h.apply_effect(&sp);
                }
                let target = self.lock.filter(|&i| !self.npcs[i].dead()).map(|i| (i, self.npcs[i].pos, self.npcs[i].stats.height));
                let aim = if def.lock_angle > 0.0 { def.lock_angle } else { 30.0 };
                let dir = crate::bullet::aim_at(from, facing, target.map(|(_, p, ht)| [p[0], p[1] + ht * 0.6, p[2]]), aim);
                crate::logln!("hero: throws goods {id} (bullet {bullet})");
                for mut b in crate::bullet::volley(&def, from, dir, -1, false) {
                    b.from_hero = true;
                    b.target = target.map(|t| crate::bullet::Target::Npc(t.0));
                    self.bullets.push(b);
                }
            }
            GoodsAction::Warp { lose } => {
                if lose {
                    crate::logln!("hero: the Darksign takes {} souls and {} humanity", self.progress.souls, self.progress.humanity);
                    self.progress.souls = 0;
                    self.progress.humanity = 0;
                }
                self.warp_home();
            }
        }
        if crate::inventory::consumable(&self.params, id) {
            self.inventory.remove(ItemKind::Goods, id, 1);
        }
    }

    /// Back to the last bonfire rested at, alive (the Homeward Bone, the Darksign): where a
    /// death would respawn him; in another map the loader carries him there ([`Self::warp_trip`]).
    pub fn warp_home(&mut self) {
        let (at, facing) = self.spawn;
        let Some((_, h)) = &mut self.hero else { return };
        h.warp([at[0], at[1] + 0.1, at[2]], facing);
        self.lock = None;
        self.throw_target = None;
        self.cam_yaw = facing;
        self.warp_trip = self.home.clone().filter(|h| h.map != self.map);
        crate::logln!("hero: warps home to {at:?}{}", self.warp_trip.as_ref().map_or(String::new(), |h| format!(" in {}", h.map)));
    }

    /// A hero's bullet (a spell) strikes enemy `j`, coming from `from`.
    fn bullet_hits_npc(&mut self, j: usize, atk: &Attack, from: [f32; 3]) {
        let n = &mut self.npcs[j];
        self.hit_sounds.push((atk.sound.event(n.stats.material), [n.pos[0], n.pos[1] + n.stats.height * 0.6, n.pos[2]]));
        let (def, def_elem) = n.defences();
        let dmg = combat::hit_damage(atk, def, def_elem) * n.effects.mods().dmg_cut;
        let alive = !n.dead() && !n.invincible;
        let mut died = n.hurt_poise(dmg, atk.poise_dmg);
        crate::logln!("spell hits {} for {dmg:.0} (hp {:.0}/{:.0})", n.name, n.stats.hp, n.stats.max_hp);
        let away = [n.pos[0] - from[0], n.pos[2] - from[2]];
        if away[0].hypot(away[1]) > 1e-3 {
            n.knock_back(away, atk.knockback, atk.knock_time);
        }
        if alive && !died {
            for def in atk.effects.iter().filter_map(|&id| crate::speffect::Def::load(&self.params, id)) {
                died |= n.apply_effect(&def).1;
            }
        }
        if died {
            reward_kill(&self.params, &mut self.progress, &mut self.rng, &mut self.drops, n, self.discovery_bonus);
        }
    }

    /// Bullets fly on, homing in on their target: one stops at the map (unless it passes
    /// through) and in what it hits (unless it passes through: then each once). The hero's
    /// spells hit enemies, the others him. Where one ends it may become another
    /// (`HitBulletID`: Fireball's explosion).
    fn tick_bullets(&mut self, dt: f32, col: &Collider) {
        if self.bullets.is_empty() {
            return;
        }
        let mut bullets = std::mem::take(&mut self.bullets);
        let mut born = Vec::new();
        for b in &mut bullets {
            let aim = match b.target {
                Some(crate::bullet::Target::Hero) => self.hero.as_ref().filter(|(_, h)| !h.dead()).map(|(_, h)| [h.body.pos[0], h.body.pos[1] + 1.0, h.body.pos[2]]),
                Some(crate::bullet::Target::Npc(j)) => self.npcs.get(j).filter(|n| !n.dead() && n.enabled).map(|n| [n.pos[0], n.pos[1] + n.stats.height * 0.6, n.pos[2]]),
                None => None,
            };
            if let Some(at) = aim {
                b.home(at, dt);
            }
            let (from, mut to) = b.advance(dt);
            let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let mut wall = false;
            if !b.def.through_map && len > 1e-6 {
                let dir = d.map(|x| x / len);
                if let Some((t, _)) = col.raycast(from, dir, len) {
                    to = [from[0] + dir[0] * t, from[1] + dir[1] * t, from[2] + dir[2] * t];
                    wall = true;
                }
            }
            let radius = b.radius();
            let mut struck = false;
            // The hero's and his phantoms' bullets hit enemies; the others him, and enemies too
            // when they hit both teams (never their shooter).
            if b.from_hero || b.def.both_teams {
                for j in 0..self.npcs.len() {
                    let n = &self.npcs[j];
                    let side = if b.from_hero { !n.ally } else { i64::from(n.entity) != b.owner };
                    if b.hit.contains(&j) || !side || !n.enabled || !n.animated || n.dead() || n.leaving || !crate::combat::hits_capsule(from, to, radius, n.pos, n.stats.radius, n.stats.height) {
                        continue;
                    }
                    // A carrier (Fireball's 6000) does nothing itself: it bursts into its child,
                    // which then hits.
                    if !b.carrier() {
                        b.hit.push(j);
                        let atk = b.def.attack.clone();
                        self.bullet_hits_npc(j, &atk, from);
                    }
                    if !b.def.penetrate || b.carrier() {
                        b.pos = to;
                        b.done = true;
                        struck = true;
                        break;
                    }
                }
            }
            let (mine, done) = (b.from_hero, b.done);
            if let Some((_, h)) = self.hero.as_mut().filter(|(_, h)| !mine && !done && !h.dead() && !b.hit_hero) {
                if b.carrier() && crate::combat::hits_capsule(from, to, radius, h.body.pos, HERO_RADIUS, HERO_HEIGHT) {
                    b.pos = to;
                    b.done = true;
                    struck = true;
                } else if crate::combat::hits_capsule(from, to, radius, h.body.pos, HERO_RADIUS, HERO_HEIGHT) {
                    b.hit_hero = true;
                    let (r, dmg) = h.receive(&b.def.attack, from);
                    crate::logln!("bullet {} -> hero: {r:?} {dmg:.0}", b.def.id);
                    // Pushed along its flight by its knockbackDist (a trap arrow's 0.45 m), as
                    // a swing pushes him.
                    if matches!(r, actor::HitResult::Hurt | actor::HitResult::Blocked | actor::HitResult::GuardBroken) {
                        h.knock_back([d[0], d[2]], b.def.attack.knockback, b.def.attack.knock_time);
                    }
                    if r == actor::HitResult::Hurt {
                        for def in b.def.attack.effects.iter().filter_map(|&id| crate::speffect::Def::load(&self.params, id)) {
                            h.apply_effect(&def);
                        }
                    }
                    let on = match r {
                        actor::HitResult::Blocked | actor::HitResult::GuardBroken => h.guard.map_or(h.material, |g| g.material),
                        _ => h.material,
                    };
                    if r != actor::HitResult::Ignored {
                        self.hit_sounds.push((b.def.attack.sound.event(on), [to[0], to[1], to[2]]));
                    }
                    if !b.def.penetrate {
                        b.done = true;
                        struck = true;
                    }
                }
            }
            if wall && !b.done {
                b.pos = to;
                b.done = true;
                struck = true;
            }
            if b.done {
                born.extend(b.children(&self.params, struck));
            }
        }
        bullets.retain(|b| !b.done);
        bullets.extend(born);
        self.bullets = bullets;
    }

    /// Character-vs-character collision: overlapping bodies (living hero and active NPCs)
    /// are pushed apart, the lighter one (by radius²) moving more, sliding along walls.
    fn separate(&mut self, active: &[bool], col: &Collider) {
        // (npc index or usize::MAX for the hero, position, radius)
        let mut bodies: Vec<(usize, [f32; 3], f32)> = Vec::new();
        if let Some((_, h)) = &self.hero {
            if !h.dead() && h.body.climbing.is_none() {
                bodies.push((usize::MAX, h.body.pos, HERO_RADIUS));
            }
        }
        for (i, n) in self.npcs.iter().enumerate() {
            if active[i] && !n.dead() && n.enabled {
                bodies.push((i, n.pos, n.stats.radius));
            }
        }
        if bodies.len() < 2 {
            return;
        }
        let mut push = vec![[0.0f32; 2]; bodies.len()];
        for a in 0..bodies.len() {
            for b in a + 1..bodies.len() {
                let (pa, ra) = (bodies[a].1, bodies[a].2);
                let (pb, rb) = (bodies[b].1, bodies[b].2);
                if (pa[1] - pb[1]).abs() > 1.5 {
                    continue;
                }
                let (dx, dz) = (pb[0] - pa[0], pb[2] - pa[2]);
                let d = (dx * dx + dz * dz).sqrt();
                let overlap = ra + rb - d;
                if overlap <= 0.0 {
                    continue;
                }
                let (nx, nz) = if d > 1e-4 { (dx / d, dz / d) } else { (1.0, 0.0) };
                let (wa, wb) = (ra * ra, rb * rb);
                let (sa, sb) = (overlap * wb / (wa + wb), overlap * wa / (wa + wb));
                push[a] = [push[a][0] - nx * sa, push[a][1] - nz * sa];
                push[b] = [push[b][0] + nx * sb, push[b][1] + nz * sb];
            }
        }
        for ((who, pos, r), p) in bodies.into_iter().zip(push) {
            if p == [0.0, 0.0] {
                continue;
            }
            let np = col.slide(pos, p, r);
            let np = [np[0], pos[1], np[2]];
            if who == usize::MAX {
                if let Some((_, h)) = &mut self.hero {
                    h.body.pos = np;
                }
            } else {
                self.npcs[who].pos = np;
            }
        }
    }

    /// Swept segment of an attack: world-space dummy polys, or a sphere in front of the chest.
    fn hit_segment(chr: &Character, skin: &[Affine], atk: &Attack, pos: [f32; 3], facing: f32) -> ([f32; 3], [f32; 3]) {
        let a = chr.dummy(atk.dummies[0], skin);
        let b = chr.dummy(atk.dummies[1], skin);
        match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) | (None, Some(a)) => (a, a),
            (None, None) => {
                let (s, c) = facing.sin_cos();
                let p = [pos[0] + s * 0.6, pos[1] + 1.1, pos[2] + c * 0.6];
                (p, [pos[0] + s * 1.6, pos[1] + 1.1, pos[2] + c * 1.6])
            }
        }
    }

    /// For each NPC, the (position, facing, health ratio) of what it faces: an enemy the
    /// nearer of the hero and his summoned phantoms; a phantom the nearest hostile NPC with
    /// its AI on within [`ALLY_RANGE`] (none: it follows the hero).
    fn focus(&self, hero: Option<([f32; 3], f32, f32)>) -> Vec<Option<([f32; 3], f32, f32)>> {
        let d2 = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
        let up = |n: &actor::Npc| n.enabled && n.animated && !n.dead() && !n.leaving;
        let of = |n: &actor::Npc| (n.pos, n.facing, n.stats.hp / n.stats.max_hp.max(1.0));
        let phantoms: Vec<_> = self.npcs.iter().filter(|n| n.ally && up(n)).map(of).collect();
        self.npcs
            .iter()
            .map(|n| {
                let near = |a: &([f32; 3], f32, f32), b: &([f32; 3], f32, f32)| d2(a.0, n.pos).total_cmp(&d2(b.0, n.pos));
                if n.ally {
                    self.npcs.iter().filter(|e| !e.ally && e.ai && e.stats.hostile && up(e) && d2(e.pos, n.pos) < ALLY_RANGE * ALLY_RANGE).map(of).min_by(near)
                } else {
                    hero.into_iter().chain(phantoms.iter().copied()).min_by(near)
                }
            })
            .collect()
    }

    /// Sends the summoned phantoms home (the area's boss died, or the hero did): they fade.
    pub fn dismiss_phantoms(&mut self) {
        for n in self.npcs.iter_mut().filter(|n| n.ally && !n.dead()) {
            n.leaving = true;
            n.state = actor::AiState::Idle;
        }
    }

    /// Pending [`World::dummy_warps`]: onto the dummy once its position is known, facing as
    /// the character it came off.
    fn land_dummy_warps(&mut self) {
        let mut pending = std::mem::take(&mut self.dummy_warps);
        pending.retain_mut(|(e, dest, dummy, left)| {
            let Some((at, facing)) = self.npcs.iter().find(|n| n.entity as i64 == *dest).and_then(|n| Some((n.dummy_pos.iter().find(|d| d.0 == *dummy)?.1, n.facing))) else {
                *left = left.saturating_sub(1);
                return *left > 0;
            };
            if let Some(n) = self.npcs.iter_mut().find(|n| n.entity as i64 == *e) {
                (n.pos, n.facing) = (at, facing);
                crate::logln!("warp {e} onto {dest}'s dummy {dummy} at {at:?}");
            }
            false
        });
        self.dummy_warps = pending;
    }

    fn resolve_hits(&mut self, chars: &[&Character]) {
        let Some((hci, hero)) = &mut self.hero else { return };
        // Rolling into a breakable smashes it.
        if hero.action == actor::Action::Roll {
            let p = hero.body.pos;
            for (i, b) in self.breakables.iter_mut().enumerate().filter(|(_, b)| b.intact()) {
                let base = b.base();
                let hd = ((p[0] - base[0]).powi(2) + (p[2] - base[2]).powi(2)).sqrt();
                if hd < b.radius() + HERO_RADIUS + 0.1 && p[1] + HERO_HEIGHT > base[1] && p[1] < base[1] + b.height() && b.damage(ROLL_OBJ_ATK, p) {
                    self.broken.push(i);
                }
            }
        }
        // Hero swing -> NPCs (each swing hits an NPC at most once).
        if let Some(judge) = hero.judge {
            let attrs = if hero.two_handed { combat::two_handed_attrs(&self.progress.attrs) } else { self.progress.attrs };
            let atk = if hero.judge_row { combat::pc_behavior_attack(&self.params, self.weapon, judge as i64, &attrs) } else { combat::pc_attack(&self.params, self.weapon, judge as i64, &attrs) };
            let mut atk = atk.unwrap_or_else(|| fallback_attack(true));
            atk.phys = hero.effects.mods().attack(atk.phys);
            let (a, b) = Self::hit_segment(chars[*hci], &self.hero_skin, &atk, hero.body.pos, hero.facing);
            for (i, o) in self.breakables.iter_mut().enumerate().filter(|(_, o)| o.intact() && o.hit_by != hero.swings) {
                if combat::hits_capsule(a, b, atk.radius, o.base(), o.radius(), o.height()) {
                    o.hit_by = hero.swings;
                    if o.damage(atk.obj, hero.body.pos) {
                        self.broken.push(i);
                    }
                }
            }
            let throw = self.throw_target.filter(|_| hero.action == actor::Action::Throw);
            for (i, n) in self.npcs.iter_mut().enumerate().filter(|(_, n)| !n.dead() && n.animated && n.enabled && !n.ally && n.hit_by != hero.swings) {
                // Backstab/riposte strikes land on the held victim only.
                let body = match throw {
                    Some(t) => t == i,
                    None => combat::hits_capsule(a, b, atk.radius, n.pos, n.stats.radius, n.stats.height),
                };
                // Its tail (a part the scripts made): reaches past the body's capsule.
                let tail = n.tail_part().filter(|_| throw.is_none() && combat::hits_tail(a, b, atk.radius, &n.tail, tail_radius(n.stats.radius)));
                if body || tail.is_some() {
                    n.hit_by = hero.swings;
                    self.hit_sounds.push((atk.sound.event(n.stats.material), [n.pos[0], n.pos[1] + n.stats.height * 0.6, n.pos[2]]));
                    let (def, def_elem) = n.defences();
                    let mut dmg = combat::hit_damage(&atk, def, def_elem) * n.effects.mods().dmg_cut;
                    if let Some(k) = tail {
                        let p = &mut n.parts[k];
                        p.hp -= dmg * p.damage_rate;
                        crate::logln!("hit {}'s tail (part {}) for {:.0}: {:.0}/{:.0}", n.name, p.id, dmg * p.damage_rate, p.hp.max(0.0), p.max_hp);
                        if !body {
                            dmg *= p.body_rate;
                        }
                    }
                    let alive = !n.dead() && !n.invincible;
                    let mut died = n.hurt_poise(dmg, atk.poise_dmg);
                    crate::logln!("hit {} for {dmg:.0} (judge {judge}, hp {:.0}/{:.0})", n.name, n.stats.hp, n.stats.max_hp);
                    // Pushed away from the hero by the swing's knockbackDist, less its resistance.
                    let away = [n.pos[0] - hero.body.pos[0], n.pos[2] - hero.body.pos[2]];
                    n.knock_back(if away[0].hypot(away[1]) > 1e-3 { away } else { [hero.facing.sin(), hero.facing.cos()] }, atk.knockback, atk.knock_time);
                    if alive && !died {
                        for def in atk.effects.iter().filter_map(|&id| crate::speffect::Def::load(&self.params, id)) {
                            died |= n.apply_effect(&def).1;
                        }
                    }
                    if died {
                        reward_kill(&self.params, &mut self.progress, &mut self.rng, &mut self.drops, n, self.discovery_bonus);
                    }
                }
            }
        }
        // NPC swings: an enemy's at the hero and his phantoms, a phantom's at the enemies (one
        // victim a swing).
        for i in 0..self.npcs.len() {
            let n = &self.npcs[i];
            let Some(judge) = n.judge else { continue };
            if n.hit_target == n.swings || !n.enabled {
                continue;
            }
            // Human NPCs swing player motions: rated by their own weapon and attributes.
            let atk = match &n.human {
                Some(h) => combat::pc_attack(&self.params, h.weapon(), judge as i64, &h.attrs),
                None => combat::npc_attack(&self.params, n.stats.variation, judge as i64),
            };
            let mut atk = atk.unwrap_or_else(|| fallback_attack(false));
            atk.phys = n.effects.mods().attack(atk.phys);
            let (a, b) = Self::hit_segment(chars[n.chr], &self.npc_skins[i], &atk, n.pos, n.facing);
            let ally = n.ally;
            let on_hero = !ally && !hero.dead() && combat::hits_capsule(a, b, atk.radius, hero.body.pos, HERO_RADIUS, HERO_HEIGHT);
            if !on_hero {
                let victim = (0..self.npcs.len()).find(|&j| {
                    let v = &self.npcs[j];
                    j != i && v.ally != ally && v.enabled && v.animated && !v.dead() && !v.leaving && combat::hits_capsule(a, b, atk.radius, v.pos, v.stats.radius, v.stats.height)
                });
                let Some(j) = victim else { continue };
                self.npcs[i].hit_target = self.npcs[i].swings;
                let name = self.npcs[i].name.clone();
                let (from, from_facing) = (self.npcs[i].pos, self.npcs[i].facing);
                let v = &mut self.npcs[j];
                self.hit_sounds.push((atk.sound.event(v.stats.material), [v.pos[0], v.pos[1] + v.stats.height * 0.6, v.pos[2]]));
                let (def, def_elem) = v.defences();
                let dmg = combat::hit_damage(&atk, def, def_elem) * v.effects.mods().dmg_cut;
                let alive = !v.dead() && !v.invincible;
                let mut died = v.hurt_poise(dmg, atk.poise_dmg);
                let away = [v.pos[0] - from[0], v.pos[2] - from[2]];
                v.knock_back(if away[0].hypot(away[1]) > 1e-3 { away } else { [from_facing.sin(), from_facing.cos()] }, atk.knockback, atk.knock_time);
                crate::logln!("{name} -> {}: {dmg:.0} (judge {judge}, hp {:.0}/{:.0})", v.name, v.stats.hp, v.stats.max_hp);
                if alive && !died {
                    for def in atk.effects.iter().filter_map(|&id| crate::speffect::Def::load(&self.params, id)) {
                        died |= v.apply_effect(&def).1;
                    }
                }
                // The hero gets the souls of what his phantom kills.
                if died && !v.ally {
                    reward_kill(&self.params, &mut self.progress, &mut self.rng, &mut self.drops, v, self.discovery_bonus);
                }
                continue;
            }
            let n = &mut self.npcs[i];
            {
                n.hit_target = n.swings;
                let (r, dmg) = hero.receive(&atk, n.pos);
                crate::logln!("{} -> hero: {r:?} {dmg:.0} (judge {judge}, hp {:.0}/{:.0}, stamina {:.0})", n.name, hero.hp, hero.max_hp, hero.stamina);
                // The blow sounds on his shield when he blocks, else on his armour.
                let target = match r {
                    actor::HitResult::Blocked | actor::HitResult::GuardBroken | actor::HitResult::Parried => hero.guard.map_or(hero.material, |g| g.material),
                    actor::HitResult::Hurt => hero.material,
                    _ => -1,
                };
                if target >= 0 {
                    let p = hero.body.pos;
                    self.hit_sounds.push((atk.sound.event(target), [p[0], p[1] + HERO_HEIGHT * 0.6, p[2]]));
                }
                // Pushed away from the attacker by the hit's knockbackDist (a hollow's slash
                // 0.45 m, the Asylum Demon's hammer 1.8 m), whether he reels, blocks or stands.
                if matches!(r, actor::HitResult::Hurt | actor::HitResult::Blocked | actor::HitResult::GuardBroken) {
                    let away = [hero.body.pos[0] - n.pos[0], hero.body.pos[2] - n.pos[2]];
                    let dir = if away[0].hypot(away[1]) > 1e-3 { away } else { [n.facing.sin(), n.facing.cos()] };
                    hero.knock_back(dir, atk.knockback, atk.knock_time);
                }
                if r == actor::HitResult::Parried {
                    n.parried();
                }
                if r == actor::HitResult::Hurt {
                    for def in atk.effects.iter().filter_map(|&id| crate::speffect::Def::load(&self.params, id)) {
                        hero.apply_effect(&def);
                    }
                }
            }
        }
    }

    /// DS1's death, once the death clip has played: souls and humanity left in a bloodstain
    /// where he last stood (the one before is lost), human form gone ("If the player dies in
    /// Human Form, they will also respawn in Hollowed form", fextralife), back at the bonfire
    /// with full HP and Estus, his spells' casts back (the respawn is a rest: [?] not on the
    /// wiki pages read), the enemies reset. A worn Ring of Sacrifice (126, SpEffect stateInfo
    /// 159) or Rare one (127, 160) shatters instead: "souls and humanity are not lost", the
    /// human form stays, "No bloodstain will be left behind" and an old one stays.
    fn respawn_if_dead(&mut self) {
        let sacrifice = self.sacrifice_ring();
        let Some((_, hero)) = &mut self.hero else { return };
        if hero.dead() && hero.dead_time > RESPAWN_DELAY {
            self.deaths += 1;
            if let Some(slot) = sacrifice {
                let ring = self.equipment.ids[slot];
                crate::logln!("Ring of Sacrifice {ring} shattered: nothing lost");
                self.equipment.ids[slot] = crate::equip::BARE[slot];
                self.inventory.remove(crate::inventory::ItemKind::Accessory, ring, 1);
                self.equip_changed = true;
            } else {
                self.progress.die(self.last_ground);
            }
            self.equipment.refill_spells(&self.params);
            crate::logln!("respawn #{} at {:?}", self.deaths, self.spawn.0);
            let Some((_, hero)) = &mut self.hero else { return };
            hero.respawn(self.spawn.0, self.spawn.1);
            self.lock = None;
            self.throw_target = None;
            self.cam_yaw = self.spawn.1;
            for n in &mut self.npcs {
                n.reset();
            }
        }
    }

    /// The ring slot holding a Ring of Sacrifice (its SpEffect's `stateInfo` 159, the Rare
    /// one's 160), if one is worn.
    fn sacrifice_ring(&self) -> Option<usize> {
        (0..crate::equip::SLOTS).filter(|&s| crate::equip::slot_kind(s) == crate::inventory::ItemKind::Accessory).find(|&s| {
            let sp = self.params.resolve("EquipParamAccessory", self.equipment.ids[s]).and_then(|r| self.params.int("EquipParamAccessory", r, "refId"));
            sp.and_then(|sp| self.params.int("SpEffectParam", sp, "stateInfo")).is_some_and(|i| i == 159 || i == 160)
        })
    }

    /// Applies SpEffectParam row `id` to a character (EMEVD SetSpEffect, goods). Returns
    /// None if the row or the character does not exist.
    pub fn apply_speffect(&mut self, to: EffectTarget, id: i64) -> Option<crate::speffect::Outcome> {
        let def = crate::speffect::Def::load(&self.params, id)?;
        match to {
            EffectTarget::Hero => Some(self.hero.as_mut()?.1.apply_effect(&def)),
            EffectTarget::Npc(i) => {
                let n = self.npcs.get_mut(i)?;
                let (o, died) = n.apply_effect(&def);
                if died {
                    reward_kill(&self.params, &mut self.progress, &mut self.rng, &mut self.drops, n, self.discovery_bonus);
                }
                Some(o)
            }
        }
    }

    /// Removes SpEffect `id` from a character (EMEVD ClearSpEffect). Returns whether it was active.
    pub fn clear_speffect(&mut self, to: EffectTarget, id: i64) -> bool {
        match to {
            EffectTarget::Hero => self.hero.as_mut().is_some_and(|(_, h)| h.effects.clear(id)),
            EffectTarget::Npc(i) => self.npcs.get_mut(i).is_some_and(|n| n.effects.clear(id)),
        }
    }

    /// Sets the respawn bonfire (also the respawn point when it is in this map; in another map
    /// the respawn lands there in world coordinates and [`World::respawn_trip`] loads it).
    pub fn set_home(&mut self, home: Option<Home>) {
        if let Some(h) = &home {
            self.spawn = (h.pos, h.facing);
        }
        self.home = home;
    }

    /// After a death respawn: the bonfire to travel to when it lies in another map.
    pub fn respawn_trip(&mut self) -> Option<Home> {
        if self.deaths == self.respawns_seen {
            return None;
        }
        self.respawns_seen = self.deaths;
        self.home.clone().filter(|h| h.map != self.map)
    }

    /// Re-derives the hero's max HP/stamina from the attributes (after a level up), keeping
    /// the current HP/stamina fractions.
    pub fn apply_progress(&mut self) {
        let Some((_, h)) = &mut self.hero else { return };
        let (hp, st) = (self.progress.max_hp(), self.progress.max_stamina());
        h.hp = h.hp / h.max_hp.max(1.0) * hp;
        h.stamina = h.stamina / h.max_stamina.max(1.0) * st;
        h.max_hp = hp;
        h.max_stamina = st;
        self.update_load();
        // The base defences grow with the level.
        self.apply_equipment();
    }

    /// Derives the hero's defences, poise, guard, resistances, always-on SpEffects, weapon,
    /// attack cost and roll from `self.equipment`.
    /// The Estus Flask heals by its reinforcement ([`Progress::estus_level`]).
    ///
    /// [`Progress::estus_level`]: crate::progress::Progress::estus_level
    pub fn sync_estus(&mut self) {
        let level = self.progress.estus_level.clamp(0, crate::progress::ESTUS_LEVEL_MAX);
        if let (Some((_, h)), Some(heal)) = (self.hero.as_mut(), self.params.estus_heal(level)) {
            h.estus.heal = heal;
        }
    }

    /// What the player owns, as talk scripts ask (`f16`): goods, weapons, armour and rings by
    /// DS1's item type, and the Estus Flask as its level's goods (201 + 2 x level, or the empty
    /// 200 + 2 x level).
    pub fn owned_items(&self) -> crate::talk::Owned {
        use crate::inventory::ItemKind;
        let mut out: crate::talk::Owned = self
            .inventory
            .items
            .iter()
            .filter(|it| it.num > 0 && !(it.kind == ItemKind::Goods && (200..=215).contains(&it.id)))
            .map(|it| (match it.kind { ItemKind::Weapon => 0, ItemKind::Protector => 1, ItemKind::Accessory => 2, ItemKind::Goods => 3 }, it.id as i32))
            .collect();
        if let Some((_, h)) = self.hero.as_ref().filter(|(_, h)| h.estus.max > 0) {
            let empty = i32::from(h.estus.charges == 0);
            out.insert((3, 201 - empty + 2 * self.progress.estus_level.clamp(0, crate::progress::ESTUS_LEVEL_MAX) as i32));
        }
        out
    }

    /// A talk script's change to the player's items ([`crate::talk::ItemRequest`]): the Fire
    /// Keeper takes a Fire Keeper Soul and reinforces the Estus Flask (goods 200..215 are its
    /// levels, two per level: empty and full).
    pub fn talk_item(&mut self, r: crate::talk::ItemRequest) {
        use crate::inventory::{Item, ItemKind};
        use crate::talk::ItemRequest;
        let kind = |t: i32| match t {
            0 => Some(ItemKind::Weapon),
            1 => Some(ItemKind::Protector),
            2 => Some(ItemKind::Accessory),
            3 => Some(ItemKind::Goods),
            _ => None,
        };
        match r {
            ItemRequest::Replace { from, to } if (200..=215).contains(&from) && (200..=215).contains(&to) => {
                self.progress.estus_level = ((to as i64 - 200) / 2).clamp(0, crate::progress::ESTUS_LEVEL_MAX);
                self.sync_estus();
                let heal = self.hero.as_ref().map_or(0.0, |(_, h)| h.estus.heal);
                crate::logln!("Estus Flask +{}: heals {heal} HP", self.progress.estus_level);
            }
            ItemRequest::Replace { from, to } => {
                if self.inventory.remove(ItemKind::Goods, from as i64, 1) > 0 {
                    self.inventory.add(Item { kind: ItemKind::Goods, id: to as i64, num: 1 });
                }
            }
            ItemRequest::Change { kind: k, id, delta } => match (kind(k), delta) {
                (Some(kind), d) if d < 0 => {
                    self.inventory.remove(kind, id as i64, d.unsigned_abs());
                }
                (Some(kind), d) if d > 0 => self.inventory.add(Item { kind, id: id as i64, num: d as u32 }),
                _ => {}
            },
            ItemRequest::Gesture(n) => {
                self.progress.locked_gestures &= !(1 << n);
                crate::logln!("learned gesture {n}: {}", crate::actor::GESTURE_CLIPS.get(n as usize).map_or("?", |g| g.0));
            }
        }
    }

    pub fn apply_equipment(&mut self) {
        use crate::equip;
        self.sync_estus();
        let s = equip::stats(&self.params, &self.equipment);
        self.base_def = crate::progress::base_defences(&self.params, &self.progress);
        let base = self.base_def;
        self.weapon = self.equipment.ids[equip::RIGHT];
        self.load[0] = s.weight;
        let stamina = |j: Option<i64>| j.and_then(|j| combat::pc_attack(&self.params, self.weapon, j, &self.progress.attrs)).map(|a| a.stamina).filter(|&c| c > 0.0);
        let cost = stamina(self.attack_judge).unwrap_or(actor::ATTACK_COST);
        let heavy_cost = stamina(self.heavy_judge).unwrap_or(cost * actor::HEAVY_COST_FACTOR);
        let resident: Vec<_> = s.resident.iter().filter_map(|&id| crate::speffect::Def::load(&self.params, id)).collect();
        self.discovery_bonus = s.resident.iter().any(|&id| self.params.int("SpEffectParam", id, "stateInfo") == Some(crate::progress::ITEM_DISCOVERY_STATE));
        self.hero_mask = !crate::character::armour_hidden(&self.params, &self.equipment.ids);
        let Some((_, h)) = &mut self.hero else { return };
        h.material = s.material;
        h.def = base[0] + s.def_phys;
        h.def_elem = std::array::from_fn(|k| base[k + 1] + s.def_elem[k]);
        // Two-handing blocks with the weapon itself (no parry).
        let weapon_guard = combat::guard_of(&self.params, self.weapon).map(|g| combat::Guard { parry: false, ..g });
        (h.guard, h.other_guard) = if h.two_handed { (weapon_guard, s.guard) } else { (s.guard, weapon_guard) };
        // Full poise stays full; otherwise it keeps what is left.
        h.poise = if h.poise >= h.max_poise { s.poise } else { h.poise.min(s.poise) };
        h.max_poise = s.poise;
        self.armour_resist = s.resist;
        self.resist_for = None;
        h.effects.set_resident(&resident);
        h.attack_cost = cost;
        h.heavy_cost = heavy_cost;
        h.hp = h.hp.min(h.hp_cap());
        crate::logln!("equipment {:?}: def {} poise {} weight {} resident {:?}", self.equipment.ids, h.def, h.max_poise, s.weight, s.resident);
        self.update_load();
        self.refresh_resist();
    }

    /// Per frame at a bonfire (`rested`: a rest began this frame). Its menu opens once the hero
    /// has sat down, and again when the level-up screen closes (DS1 goes back to it); knocked
    /// out of his seat (or dead), he isn't resting any more.
    pub fn rest_frame(&mut self, rested: bool) {
        if rested && self.hero.is_some() {
            self.resting = Some(0);
        }
        let Some(sel) = self.resting else { return };
        let Some((_, h)) = &self.hero else { return };
        let sitting = matches!(h.action, actor::Action::Rest(0 | 1)) || h.clips.rest.is_none();
        if !sitting || h.dead() {
            self.resting = None;
            self.bonfire_menu = None;
            self.level_menu = None;
            self.attune_menu = None;
        } else if self.bonfire_menu.is_none() && self.level_menu.is_none() && self.attune_menu.is_none() && h.seated() {
            self.bonfire_menu = Some(sel);
        }
    }

    /// The bonfire's Attune Magic: its menu gives way to the spell list (menu.drb C05); closing
    /// that goes back to the bonfire's menu at the same row ([`World::rest_frame`]).
    pub fn open_attune(&mut self) {
        if let Some(sel) = self.bonfire_menu.take() {
            self.resting = Some(sel);
            self.attune_menu = Some(0);
        }
    }

    /// Leave (or B) at the bonfire: the menu closes and the hero stands up.
    pub fn leave_bonfire(&mut self) {
        self.bonfire_menu = None;
        self.resting = None;
        if let Some((_, h)) = &mut self.hero {
            h.rise();
        }
    }

    /// The hero's status resistances: the attributes' and humanity's (see
    /// [`crate::progress::base_resist`]) plus the armour's. Cheap when nothing changed.
    pub fn refresh_resist(&mut self) {
        let key = (self.progress.attrs, self.progress.humanity);
        if self.resist_for == Some(key) {
            return;
        }
        let base = crate::progress::base_resist(&self.params, &self.progress).unwrap_or(actor::HERO_RESIST);
        if let Some((_, h)) = &mut self.hero {
            h.effects.resist = std::array::from_fn(|k| base[k] + self.armour_resist[k]);
            self.resist_for = Some(key);
        }
    }

    /// Re-derives the equip load capacity (Endurance, ring modifiers) and the roll tier.
    pub fn update_load(&mut self) -> usize {
        let Some((_, h)) = &mut self.hero else { return 0 };
        self.load[1] = crate::equip::equip_load(self.progress.attrs[crate::progress::END], h.effects.mods().weight_rate);
        let tier = crate::equip::roll_tier(self.load[0] / self.load[1].max(1e-3));
        h.set_load(tier);
        tier
    }

    /// Rebuilds the hero's model `chr` for the current equipment (after [`World::equip`] sets
    /// `equip_changed`): armour and weapon meshes, the weapons' motion groups and clips, and
    /// the light attack's stamina judge. `class` gives the body (sex, face). The renderer
    /// uploads `chr` again afterwards.
    pub fn rebuild_hero(&mut self, vfs: &crate::vfs::Vfs, chr: &mut Character, class: i32, max_tex: usize) -> crate::Result<()> {
        let mut l = crate::character::loadout_with(vfs, &self.params, class, &self.equipment.ids)?;
        l.flask = true;
        chr.reequip(vfs, &l, &crate::material::Library::load(vfs), max_tex);
        let Some((_, h)) = &mut self.hero else { return Ok(()) };
        let (one, two) = actor::Clips::grips(chr, &l);
        // A new weapon is taken in one hand, as DS1 does.
        if h.two_handed {
            h.two_handed = false;
            std::mem::swap(&mut h.guard, &mut h.other_guard);
        }
        h.clips = one;
        h.other_grip = two.map(Box::new);
        if h.action == actor::Action::Idle {
            if let Some(i) = h.clips.idle {
                h.anim.play(i, true, 0.0);
            }
        }
        self.attack_judge = attack_judge(&h.clips, chr);
        self.heavy_judge = heavy_judge(&h.clips, chr);
        self.apply_equipment();
        Ok(())
    }

    /// D-pad left/right: swaps `hand`'s weapon with its second slot when the hero is free
    /// to (standing or moving, not attacking, rolling, drinking or staggered). The caller
    /// rebuilds the model (`equip_changed`).
    pub fn cycle_weapon(&mut self, hand: usize) -> bool {
        if !self.hero.as_ref().is_some_and(|(_, h)| h.free()) || !self.equipment.swap(hand) {
            return false;
        }
        self.equip_changed = true;
        self.apply_equipment();
        crate::logln!("weapon swap: {:?}", self.equipment.ids);
        true
    }

    /// Whether goods `id` is at hand: the Estus Flask once the hero has one, other goods while
    /// any are carried.
    pub fn carried(&self, id: i64) -> bool {
        if id == crate::equip::ESTUS {
            return self.hero.as_ref().is_none_or(|(_, h)| h.estus.max > 0);
        }
        id > 0 && self.inventory.count(crate::inventory::ItemKind::Goods, id) > 0
    }

    /// The goods in usable-item slot `k`, while carried (a used-up item leaves its slot empty).
    pub fn slot_goods(&self, k: usize) -> Option<i64> {
        self.equipment.items.get(k).copied().filter(|&id| self.carried(id))
    }

    /// What the D-pad cycles through: the filled usable-item slots, in slot order.
    pub fn quick_items(&self) -> Vec<i64> {
        (0..crate::equip::ITEM_SLOTS).filter_map(|k| self.slot_goods(k)).collect()
    }

    /// The usable item in use (the item button and the HUD's bottom slot): the chosen one while
    /// it is in a slot and carried, else the first filled slot; -1 when all are empty.
    pub fn quick_item(&self) -> i64 {
        let items = self.quick_items();
        if items.contains(&self.equipment.quick) { self.equipment.quick } else { items.first().copied().unwrap_or(-1) }
    }

    /// D-pad down: the next filled usable-item slot.
    pub fn cycle_quick(&mut self) {
        let items = self.quick_items();
        let at = items.iter().position(|&i| i == self.quick_item()).unwrap_or(0);
        if let Some(&next) = items.get((at + 1) % items.len().max(1)) {
            self.equipment.quick = next;
        }
        crate::logln!("quick item: {}", self.equipment.quick);
    }

    /// Adds an item to the inventory; goods DS1 auto-equips (EquipParamGoods `isAutoEquip`)
    /// also go into the first empty usable-item slot unless they already have one.
    pub fn obtain(&mut self, it: crate::inventory::Item) {
        self.inventory.add(it);
        self.auto_equip(it);
        // The Estus Flask (goods 200..215, Oscar's gift in the Asylum): the hero has none until
        // then; the first one comes full.
        if it.kind == crate::inventory::ItemKind::Goods && (200..=215).contains(&it.id) {
            if let Some((_, h)) = self.hero.as_mut().filter(|(_, h)| h.estus.max == 0) {
                h.estus.max = crate::actor::ESTUS_MAX;
                h.estus.refill();
                crate::logln!("Estus Flask: {} charges", h.estus.max);
            }
        }
    }

    /// The usable-item slot half of [`World::obtain`] (for items already added).
    pub fn auto_equip(&mut self, it: crate::inventory::Item) {
        use crate::equip::ITEM_SLOTS;
        if it.kind != crate::inventory::ItemKind::Goods || self.equipment.items.contains(&it.id) || !crate::equip::goods_auto_equip(&self.params, it.id) {
            return;
        }
        if let Some(k) = (0..ITEM_SLOTS).find(|&k| self.slot_goods(k).is_none()) {
            self.equipment.items[k] = it.id;
            crate::logln!("usable item slot {k}: {}", it.id);
        }
    }

    /// The testing kit (`--giveall`, dev key F4): every weapon the hero lacks
    /// ([`crate::inventory::every_weapon`]), and ammo topped up to its stack. Giving it again adds
    /// nothing. Returns how many weapons were new.
    pub fn give_every_weapon(&mut self) -> usize {
        let kit = crate::inventory::every_weapon(&self.params, &self.names);
        self.give_kit(kit)
    }

    /// The whole testing kit ([`crate::inventory::every_item`]): weapons, armour, rings and
    /// goods, stacks topped up. Returns how many kinds were new.
    pub fn give_every_item(&mut self) -> usize {
        let kit = crate::inventory::every_item(&self.params, &self.names);
        // Every gesture too: the kit is for trying everything.
        self.progress.locked_gestures = 0;
        self.give_kit(kit)
    }

    fn give_kit(&mut self, kit: Vec<crate::inventory::Item>) -> usize {
        let mut new = 0;
        for it in kit {
            let have = self.inventory.count(it.kind, it.id);
            if have < it.num {
                new += usize::from(have == 0);
                self.inventory.add(crate::inventory::Item { num: it.num - have, ..it });
            }
        }
        new
    }

    /// What a cell of the equipment screen holds (-1 when empty; a slot's bare piece as is).
    pub fn held(&self, cell: crate::equip::Cell) -> i64 {
        use crate::equip::Cell;
        match cell {
            Cell::Slot(s) => self.equipment.ids[s],
            Cell::Quick(k) => self.slot_goods(k).unwrap_or(-1),
            Cell::Arrow(_) | Cell::Bolt(_) => {
                let k = crate::equip::ammo_index(cell).unwrap_or(0);
                Some(self.equipment.ammo[k]).filter(|&id| id > 0 && self.inventory.count(crate::inventory::ItemKind::Weapon, id) > 0).unwrap_or(-1)
            }
        }
    }

    /// The items that can go into a cell, in DS1's list order: equipment that fits a slot,
    /// usable goods (the Estus Flask first) not in another usable-item slot, arrows or bolts.
    pub fn fitting(&self, cell: crate::equip::Cell) -> Vec<i64> {
        use crate::equip::{Cell, ESTUS};
        use crate::inventory::ItemKind;
        match cell {
            Cell::Slot(s) => crate::equip::candidates(&self.params, &self.inventory.items, &self.equipment, s).iter().map(|it| it.id).collect(),
            Cell::Quick(k) => {
                let elsewhere = |id: i64| (0..crate::equip::ITEM_SLOTS).any(|j| j != k && self.slot_goods(j) == Some(id));
                let mut v: Vec<i64> = Some(ESTUS).filter(|&e| self.carried(e) && !elsewhere(e)).into_iter().collect();
                v.extend(self.inventory.items.iter().filter(|it| it.kind == ItemKind::Goods && it.num > 0 && it.id != ESTUS && crate::equip::goods_equippable(&self.params, it.id) && !elsewhere(it.id)).map(|it| it.id));
                v
            }
            Cell::Arrow(_) | Cell::Bolt(_) => {
                let k = crate::equip::ammo_index(cell).unwrap_or(0);
                crate::equip::ammo_candidates(&self.params, &self.inventory.items, &self.equipment, k).iter().map(|it| it.id).collect()
            }
        }
    }

    /// Puts item `id` into a cell of the equipment screen (-1 empties it, DS1's Remove).
    pub fn put(&mut self, cell: crate::equip::Cell, id: i64) {
        use crate::equip::Cell;
        match cell {
            Cell::Slot(s) => {
                if id >= 0 || !crate::equip::is_bare(s, self.equipment.ids[s]) {
                    self.equip(s, id);
                }
            }
            Cell::Quick(k) => {
                let old = self.equipment.items[k];
                self.equipment.items[k] = id;
                // The item in use follows its slot's new item.
                if self.equipment.quick == old && id > 0 {
                    self.equipment.quick = id;
                }
            }
            Cell::Arrow(_) | Cell::Bolt(_) => {
                if let Some(k) = crate::equip::ammo_index(cell) {
                    self.equipment.ammo[k] = id;
                }
            }
        }
    }

    /// Puts item `id` into `slot` (-1 = take off: the bare piece / Fists). The item must be
    /// owned and fit.
    pub fn equip(&mut self, slot: usize, id: i64) -> bool {
        use crate::equip;
        if slot >= self.equipment.ids.len() {
            return false;
        }
        let id = if equip::is_bare(slot, id) { equip::BARE[slot] } else { id };
        if !equip::is_bare(slot, id) && !equip::candidates(&self.params, &self.inventory.items, &self.equipment, slot).iter().any(|it| it.id == id) {
            return false;
        }
        if self.equipment.ids[slot] != id {
            self.equipment.ids[slot] = id;
            self.equip_changed = true;
            self.apply_equipment();
        }
        true
    }

    /// Equipment menu input: on the grid `nav` (rows) and `nav_x` (columns) move, `confirm`
    /// lists the slot's items, `remove` takes the slot's item off (DS1's X) and `close`
    /// leaves; on the item list `nav` moves, `confirm` equips and `close` goes back.
    /// Returns false once the menu is closed.
    pub fn equip_input(&mut self, nav: i32, nav_x: i32, confirm: bool, close: bool) -> bool {
        self.equip_input_remove(nav, nav_x, confirm, close, false)
    }

    /// [`World::equip_input`] with DS1's Remove (X) on the grid.
    pub fn equip_input_remove(&mut self, nav: i32, nav_x: i32, confirm: bool, close: bool, remove: bool) -> bool {
        use crate::equip::{Cell, GRID};
        let Some(mut m) = self.equip_menu.take() else { return false };
        match m.pick.take() {
            None if close => return false,
            None => {
                let row = (m.cell.0 as i32 + nav).clamp(0, GRID.len() as i32 - 1) as usize;
                let len = GRID[row].len() as i32;
                let col = (m.cell.1.min(len as usize - 1) as i32 + nav_x).clamp(0, len - 1) as usize;
                m.cell = (row, col);
                let cell = m.at();
                if let Cell::Slot(slot) = cell {
                    m.slot = slot;
                }
                if remove {
                    self.put(cell, -1);
                }
                if confirm {
                    // The items that fit, the worn one first selected; nothing fits: no list.
                    // (Taking off is DS1's Remove on the grid.)
                    let ids = self.fitting(cell);
                    let cur = ids.iter().position(|&i| i == self.held(cell)).unwrap_or(0);
                    m.pick = (!ids.is_empty()).then_some((ids, cur));
                }
            }
            Some(_) if close => m.view = 0,
            Some((ids, sel)) => {
                let sel = (sel as i32 + nav).rem_euclid(ids.len() as i32) as usize;
                if remove {
                    // Toggle Display: list, figures, description (no figures for goods and rings).
                    let figures = matches!(m.at(), crate::equip::Cell::Slot(s) if crate::equip::slot_kind(s) != crate::inventory::ItemKind::Accessory) || crate::equip::ammo_index(m.at()).is_some();
                    m.view = match (m.view, figures) {
                        (0, false) => 2,
                        (v, _) => (v + 1) % 3,
                    };
                }
                if confirm {
                    self.put(m.at(), ids[sel]);
                    m.view = 0;
                } else {
                    m.pick = Some((ids, sel));
                }
            }
        }
        self.equip_menu = Some(m);
        true
    }

    /// Toggle Status (Y): the next page of the menus' status column.
    pub fn toggle_status(&mut self) {
        self.status_page = (self.status_page + 1) % 3;
    }

    /// The Start menu page on screen (its index in [`START_ENTRIES`]): the inventory, the
    /// equipment grid, the status or the system page; None elsewhere (and in the equipment's
    /// item list).
    pub fn menu_page(&self) -> Option<usize> {
        if self.item_menu.is_some() {
            return Some(0);
        }
        if let Some(m) = &self.equip_menu {
            return m.pick.is_none().then_some(1);
        }
        match self.start_menu.map(|m| m.page) {
            Some(StartPage::Status) => Some(2),
            Some(StartPage::System(_)) => Some(3),
            _ => None,
        }
    }

    /// LB / RB: the previous or next Start menu page, as the header's icons (wrapping).
    pub fn switch_page(&mut self, dir: i32) -> bool {
        let Some(cur) = self.menu_page() else { return false };
        let n = START_ENTRIES.len() as i32;
        let next = (cur as i32 + dir).rem_euclid(n) as usize;
        self.item_menu = None;
        self.item_view = false;
        self.equip_menu = None;
        self.start_menu = None;
        match next {
            0 => {
                self.item_menu = Some(0);
                self.item_popup = None;
            }
            1 => self.equip_menu = Some(EquipMenu::default()),
            2 => self.start_menu = Some(StartMenu { sel: 2, page: StartPage::Status }),
            _ => self.start_menu = Some(StartMenu { sel: 3, page: StartPage::System(0) }),
        }
        true
    }

    /// Uses (consumes) a goods item: soul items grant souls, healing items restore HP,
    /// humanity adds soft humanity. Returns false if it has no usable effect or none is owned.
    pub fn use_item(&mut self, id: i64) -> bool {
        use crate::inventory::{GoodsUse, ItemKind};
        if self.inventory.count(ItemKind::Goods, id) == 0 {
            return false;
        }
        let effect = crate::inventory::goods_use(&self.params, id);
        match effect.clone() {
            GoodsUse::Souls(n) => self.progress.souls += n,
            GoodsUse::Humanity(n) => self.progress.humanity += n,
            GoodsUse::Heal(hp) => match &mut self.hero {
                Some((_, h)) if !h.dead() => h.hp = (h.hp + hp).min(h.hp_cap()),
                _ => return false,
            },
            GoodsUse::Effects(fx) => {
                if self.hero.as_ref().is_none_or(|(_, h)| h.dead()) {
                    return false;
                }
                for sp in fx {
                    self.apply_speffect(EffectTarget::Hero, sp);
                }
            }
            GoodsUse::None => return false,
        }
        if crate::inventory::consumable(&self.params, id) {
            self.inventory.remove(ItemKind::Goods, id, 1);
        }
        crate::logln!("used goods {id}: {effect:?}");
        true
    }

    /// Start menu input: `nav` moves, `confirm` opens the entry (Inventory and Equipment
    /// replace the Start menu, a gesture closes it and plays), `close` steps back a page or
    /// closes. Returns true when Quit Game was chosen.
    /// The gesture button (G / pad Select): opens the gesture list, or closes it.
    /// The gestures the hero knows, as indices into [`crate::actor::GESTURE_CLIPS`] (the
    /// gesture list's rows, in DS1's order).
    pub fn known_gestures(&self) -> Vec<usize> {
        (0..crate::actor::GESTURE_CLIPS.len()).filter(|&g| self.progress.locked_gestures & (1 << g) == 0).collect()
    }

    pub fn toggle_gestures(&mut self) {
        match self.start_menu {
            Some(StartMenu { page: StartPage::Gestures(_), .. }) => self.start_menu = None,
            None if self.item_menu.is_none() && self.equip_menu.is_none() && self.shop.is_none() && self.level_menu.is_none() && self.attune_menu.is_none() => {
                self.start_menu = Some(StartMenu { sel: 0, page: StartPage::Gestures(0) });
            }
            _ => {}
        }
    }

    pub fn start_menu_input(&mut self, nav: i32, confirm: bool, close: bool) -> bool {
        let Some(mut m) = self.start_menu else { return false };
        let wrap = |sel: usize, n: usize| (sel as i32 + nav).rem_euclid(n as i32) as usize;
        match m.page {
            StartPage::Top if close => {
                self.start_menu = None;
                return false;
            }
            StartPage::Top if confirm => match START_ENTRIES[m.sel] {
                "Inventory" => {
                    self.start_menu = None;
                    self.item_menu = Some(0);
                    self.item_popup = None;
                    return false;
                }
                "Equipment" => {
                    self.start_menu = None;
                    self.equip_menu = Some(Default::default());
                    return false;
                }
                "Status" => m.page = StartPage::Status,
                _ => m.page = StartPage::System(0),
            },
            StartPage::Top => m.sel = wrap(m.sel, START_ENTRIES.len()),
            StartPage::System(_) if close => m.page = StartPage::Top,
            StartPage::System(_) if confirm => {
                self.start_menu = None;
                crate::logln!("start menu: quit game");
                return true;
            }
            StartPage::System(s) => m.page = StartPage::System(wrap(s, SYSTEM_ENTRIES.len())),
            // Gestures have their own button: back closes the list.
            StartPage::Gestures(_) if close => {
                self.start_menu = None;
                return false;
            }
            StartPage::Gestures(row) if confirm => {
                self.start_menu = None;
                let Some(g) = self.known_gestures().get(row).copied() else { return false };
                if let Some((_, h)) = &mut self.hero {
                    if !h.gesture(g) {
                        crate::logln!("gesture {g}: hero busy");
                    }
                }
                return false;
            }
            StartPage::Gestures(g) => m.page = StartPage::Gestures(wrap(g, self.known_gestures().len().max(1))),
            StartPage::Status if close || confirm => m.page = StartPage::Top,
            StartPage::Status => {}
        }
        self.start_menu = Some(m);
        false
    }

    /// Inventory menu input: `nav` moves the selection, `confirm` uses the selected goods,
    /// `close` leaves the menu.
    /// Inventory input. On the list `nav` moves, `confirm` opens DS1's item menu over the
    /// selected item ([`ItemPopup`]) and `close` leaves. In the menu `nav` picks an entry and
    /// `confirm` takes it; in its questions `nav_x` moves between OK and CANCEL and `nav` (up:
    /// more) sets how many to drop; `close` steps back to the list.
    pub fn item_menu_input(&mut self, nav: i32, nav_x: i32, confirm: bool, close: bool) {
        let Some(mut sel) = self.item_menu else {
            self.item_popup = None;
            return;
        };
        let item = self.inventory.items.get(sel).copied();
        let toggle = |ok: usize| if nav_x != 0 { 1 - ok.min(1) } else { ok };
        if close && self.item_popup.is_none() {
            self.item_menu = None;
            return;
        }
        self.item_popup = match (self.item_popup, item) {
            (None, _) => {
                let n = self.inventory.items.len() as i32;
                sel = if n == 0 { 0 } else { (sel as i32 + nav).rem_euclid(n) as usize };
                (confirm && n > 0).then_some(ItemPopup::Menu(0))
            }
            (Some(_), None) => None,
            (Some(ItemPopup::Menu(_)), _) if close => None,
            (Some(ItemPopup::Menu(k)), Some(it)) if confirm => match k {
                0 => {
                    if self.item_usable(it) {
                        self.start_using(it.id);
                    }
                    None
                }
                1 if self.item_droppable(it) && it.num > 1 => Some(ItemPopup::Drop { n: 1, ok: 0 }),
                1 if self.item_droppable(it) => Some(ItemPopup::Drop { n: 1, ok: 1 }),
                1 => Some(ItemPopup::Menu(1)),
                2 => Some(ItemPopup::Move),
                _ => Some(ItemPopup::Reset { ok: 1 }),
            },
            (Some(ItemPopup::Menu(k)), _) => Some(ItemPopup::Menu((k as i32 + nav).rem_euclid(ITEM_MENU.len() as i32) as usize)),
            (Some(ItemPopup::Drop { .. }), _) if close => None,
            (Some(ItemPopup::Drop { n, ok }), Some(it)) if confirm => {
                if ok == 0 {
                    self.drop_item(it, n);
                }
                None
            }
            (Some(ItemPopup::Drop { n, ok }), Some(it)) => {
                let held = it.num.max(1) as i64;
                let n = (n as i64 - nav as i64 - 1).rem_euclid(held) + 1;
                Some(ItemPopup::Drop { n: n as u32, ok: toggle(ok) })
            }
            (Some(ItemPopup::Move), _) if confirm || close => None,
            (Some(ItemPopup::Move), _) => {
                sel = self.inventory.move_within(sel, nav);
                Some(ItemPopup::Move)
            }
            (Some(ItemPopup::Reset { .. }), _) if close => None,
            (Some(ItemPopup::Reset { ok }), Some(it)) if confirm => {
                if ok == 0 {
                    self.inventory.reset_order();
                    sel = self.inventory.items.iter().position(|x| x.kind == it.kind && x.id == it.id).unwrap_or(sel);
                }
                None
            }
            (Some(ItemPopup::Reset { ok }), _) => Some(ItemPopup::Reset { ok: toggle(ok) }),
        };
        self.item_menu = Some(sel.min(self.inventory.items.len().saturating_sub(1)));
    }

    /// Whether the item menu's Use Item does something for `it`: a goods item with an effect,
    /// a throw or a warp. [?] DS1's look for the others (we dim the entry) is unseen.
    pub fn item_usable(&self, it: crate::inventory::Item) -> bool {
        it.kind == crate::inventory::ItemKind::Goods && it.id != crate::equip::ESTUS && (crate::inventory::goods_action(&self.params, it.id).is_some() || crate::inventory::goods_use(&self.params, it.id) != crate::inventory::GoodsUse::None)
    }

    /// Whether the item menu's Drop takes `it` ([`crate::inventory::droppable`], and not while
    /// worn or held).
    pub fn item_droppable(&self, it: crate::inventory::Item) -> bool {
        use crate::inventory::ItemKind;
        let worn = it.kind != ItemKind::Goods && self.equipment.ids.contains(&it.id);
        crate::inventory::droppable(&self.params, it) && !worn
    }

    /// Uses goods item `id` as the item button does: with its own clip (a throw, a warp), or
    /// at once. False if neither happened.
    pub fn start_using(&mut self, id: i64) -> bool {
        let action = crate::inventory::goods_action(&self.params, id).filter(|_| self.inventory.count(crate::inventory::ItemKind::Goods, id) > 0);
        let started = match (action, &mut self.hero) {
            (Some((anim, _)), Some((_, h))) if h.free() => h.use_goods(anim),
            _ => false,
        };
        if started {
            self.item_pending = Some(id);
            crate::logln!("hero: uses goods {id}");
            return true;
        }
        action.is_none() && self.use_item(id)
    }

    /// Drops `n` of `it` at the hero's feet, where it lies as an enemy's drop does until picked
    /// up again.
    pub fn drop_item(&mut self, it: crate::inventory::Item, n: u32) {
        let Some(pos) = self.hero.as_ref().map(|(_, h)| h.body.pos) else { return };
        let n = self.inventory.remove(it.kind, it.id, n);
        if n > 0 {
            self.drops.push(Drop { pos, items: vec![(crate::inventory::Item { num: n, ..it }, 0)], from: -1 });
            crate::logln!("hero: drops {n} of {:?} {}", it.kind, it.id);
        }
    }

    /// Opens a merchant's ShopLineupParam rows `first..=last` (talk script `c1_22`), less those
    /// sold out by `flags`.
    pub fn open_shop(&mut self, first: i64, last: i64, flags: &crate::talk::Flags) {
        let mut rows = crate::inventory::shop_rows(&self.params, first, last);
        rows.retain(|r| !r.sold_out(flags));
        crate::logln!("shop {first}..={last}: {} rows", rows.len());
        self.shop = Some(ShopMenu { rows, sel: 0, note: None, ask: None, qty: 1 });
    }

    /// The most of shop row `r` one purchase can take ([`crate::inventory::shop_max`]).
    pub fn shop_max(&self, r: &crate::inventory::ShopRow) -> i64 {
        crate::inventory::shop_max(&self.params, r, self.progress.souls, self.inventory.count(r.item.kind, r.item.id), self.progress.bought(r.row))
    }

    /// Shop input: `nav` moves, `confirm` asks "Purchase for N souls?" for the selected row (a
    /// row the souls don't cover notes "Insufficient souls" instead, menu FMG 78 30002, until A
    /// or B). In the question `nav_x` moves between OK and CANCEL and `nav` (up: more) sets
    /// how many of a stackable item; OK buys them, `close` cancels the question or leaves. A
    /// row whose stock runs out leaves the list (DS1 has no "sold out" line). Returns false
    /// once the shop is closed.
    pub fn shop_input(&mut self, nav: i32, nav_x: i32, confirm: bool, close: bool, flags: &mut crate::talk::Flags) -> bool {
        let max = self.shop.as_ref().and_then(|m| m.rows.get(m.sel)).map_or(0, |r| self.shop_max(r));
        let Some(m) = &mut self.shop else { return false };
        if m.note.is_some() {
            if confirm || close {
                m.note = None;
            }
            return true;
        }
        if let Some(a) = &mut m.ask {
            if close {
                m.ask = None;
                return true;
            }
            if nav_x != 0 {
                *a = 1 - *a;
            }
            if nav != 0 && max > 1 {
                m.qty = (m.qty - 1 - nav as i64).rem_euclid(max) + 1;
            }
            if !confirm {
                return true;
            }
            let ok = *a == 0;
            m.ask = None;
            if !ok {
                return true;
            }
        } else {
            if close {
                self.shop = None;
                return false;
            }
            let n = m.rows.len() as i32;
            if n > 0 && nav != 0 {
                m.sel = (m.sel as i32 + nav).rem_euclid(n) as usize;
            }
            if confirm {
                if let Some(row) = m.rows.get(m.sel) {
                    if row.price > self.progress.souls {
                        m.note = Some(INSUFFICIENT_SOULS);
                    } else {
                        (m.ask, m.qty) = (Some(1), 1);
                    }
                }
            }
            return true;
        }
        let Some(row) = m.rows.get(m.sel).cloned() else { return true };
        let n = m.qty.clamp(1, max.max(1));
        let mut tally = self.progress.bought(row.row);
        let bought = crate::inventory::buy(&row, n, &mut self.progress.souls, &mut self.inventory, flags, &mut tally);
        if row.stock > 0 && tally > 0 {
            *self.progress.bought_mut(row.row) = tally;
        }
        match bought {
            Ok(()) => {
                crate::logln!("bought {n} x {:?} for {} souls", row.item, row.price * n);
                if row.sold_out(flags) {
                    m.rows.remove(m.sel);
                    m.sel = m.sel.min(m.rows.len().saturating_sub(1));
                }
                self.auto_equip(row.item);
            }
            Err(crate::inventory::BuyError::NotEnoughSouls) => m.note = Some(INSUFFICIENT_SOULS),
            Err(crate::inventory::BuyError::SoldOut) => {
                m.rows.remove(m.sel);
                m.sel = m.sel.min(m.rows.len().saturating_sub(1));
            }
        }
        true
    }

    /// True when the hero can retrieve the bloodstain (for the HUD prompt).
    pub fn bloodstain_prompt(&self) -> bool {
        self.hero.as_ref().is_some_and(|(_, h)| !h.dead() && self.progress.near_bloodstain(h.body.pos))
    }

    /// Small health bars over enemies' heads, as in DS1: every living non-boss enemy that has
    /// been hurt or is locked on, within [`ENEMY_BAR_RANGE`]. (head position, hp fraction).
    /// Bosses are left to their EMEVD boss bar.
    pub fn enemy_bars(&self) -> Vec<([f32; 3], f32)> {
        let Some((_, h)) = &self.hero else { return Vec::new() };
        let p = h.body.pos;
        self.npcs
            .iter()
            .enumerate()
            .filter(|&(i, n)| n.enabled && n.animated && !n.stats.boss && !n.dead() && (n.stats.hp < n.stats.max_hp || self.lock == Some(i)))
            .map(|(_, n)| n)
            .filter(|n| (0..3).map(|k| (n.pos[k] - p[k]).powi(2)).sum::<f32>() <= ENEMY_BAR_RANGE * ENEMY_BAR_RANGE)
            .map(|n| ([n.pos[0], n.pos[1] + n.stats.height + 0.3, n.pos[2]], n.stats.hp / n.stats.max_hp.max(1.0)))
            .collect()
    }

    /// Orbit camera behind the hero, pulled in front of walls (its distance smoothed by
    /// [`World::follow_walls`], never past the wall). Returns (eye, view direction).
    pub fn camera(&self, col: &Collider, dir: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
        let target = self.cam_target()?;
        let free = cam_free(col, target, dir, self.cam.dist);
        let dist = self.cam_dist.map_or(free, |d| d.min(free + CAM_WALL_GRACE));
        let back = [-dir[0], -dir[1], -dir[2]];
        Some(([target[0] + back[0] * dist, target[1] + back[1] * dist, target[2] + back[2] * dist], dir))
    }

    /// Drawn characters: (character, world-space skin, position, look); see
    /// [`actor::Npc::look`].
    pub fn instances(&self) -> Vec<(usize, &[Affine], [f32; 3], actor::Look)> {
        let mut v: Vec<(usize, &[Affine], [f32; 3], actor::Look)> = self.npcs.iter().zip(&self.npc_skins).filter(|(n, _)| n.visible()).map(|(n, s)| (n.chr, s.as_slice(), n.pos, n.look())).collect();
        if let Some((ci, h)) = &self.hero {
            v.push((*ci, &self.hero_skin, h.body.pos, actor::Look { mask: self.hero_mask, ..Default::default() }));
        }
        v
    }
}

/// How far the camera can back away from `target` along `-dir` before a wall (0.3 m short of it),
/// at most `dist`.
fn cam_free(col: &Collider, target: [f32; 3], dir: [f32; 3], dist: f32) -> f32 {
    let back = [-dir[0], -dir[1], -dir[2]];
    col.raycast(target, back, dist + 0.3).map_or(dist, |(t, _)| (t - 0.3).max(0.3))
}

/// A LockCamParam row: the camera's distance, the height above the feet it looks at and its
/// vertical field of view (radians). DS1 picks the row from the collision underfoot (MSB
/// collision parts' `LockCamParamID`: 101 close 2.2 m, 102 3.2 m, 103 5 m, the bosses' own).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CamParam {
    pub row: i16,
    pub dist: f32,
    pub height: f32,
    pub fovy: f32,
    /// How near an enemy must be to lock on (m): 15, or 7 in the dark rows (the Depths' 111).
    pub lock: f32,
}

impl CamParam {
    /// Row 0, which also serves -1 and rows the table lacks.
    pub const DEFAULT: CamParam = CamParam { row: -1, dist: CAM_DIST, height: CAM_HEIGHT, fovy: CAM_FOVY, lock: LOCK_DIST };

    pub fn row(gp: &GameParams, row: i16) -> CamParam {
        let f = |k: &str| gp.float("LockCamParam", row.max(0) as i64, k);
        match (f("camDistTarget"), f("chrOrgOffset_Y"), f("camFovY")) {
            (Some(dist), Some(height), Some(fov)) => CamParam { row, dist, height, fovy: fov.to_radians(), lock: f("chrLockRangeMaxRadius").unwrap_or(LOCK_DIST) },
            _ => CamParam { row, ..CamParam::DEFAULT },
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::actor::{AiState, Clips};
    use crate::anim::Clip;
    use crate::combat::Stats;
    use crate::hkx::{Qs, Skeleton};
    use crate::tae;

    /// A wall cutting in behind the hero pulls the camera in at once and never lets it sit
    /// behind the wall; once clear it backs out slowly to DS1's 4 m.
    #[test]
    fn the_camera_comes_in_for_walls_and_backs_out_slowly() {
        let mut w = World::new(GameParams::default(), 30.0);
        w.hero = Some((0, actor::Hero::new([0.0, 0.0, 0.0], 0.0, Clips::default())));
        (w.cam_yaw, w.cam_pitch) = (0.0, 0.0);
        let open = Collider::new(Vec::new(), 8.0);
        let z = -1.5;
        let wall = Collider::new(vec![[[-5.0, -5.0, z], [5.0, -5.0, z], [-5.0, 5.0, z]], [[5.0, 5.0, z], [-5.0, 5.0, z], [5.0, -5.0, z]]], 8.0);
        let dir = crate::math::dir_from_angles(0.0, 0.0);
        let dt = 1.0 / 30.0;
        for _ in 0..30 {
            w.follow_walls(dt, &open);
        }
        assert!((w.camera(&open, dir).unwrap().0[2] + CAM_DIST).abs() < 1e-3, "4 m back in the open");
        // A wall the smoothing hasn't seen yet: the view is still in front of it.
        let eye = w.camera(&wall, dir).unwrap().0[2];
        assert!(eye > z + 0.05 && eye < z + 0.35, "in front of the wall at once: {eye}");
        // A wall just inside the 4 m: the camera comes in within a few frames.
        let far = -4.2;
        let near_wall = Collider::new(vec![[[-5.0, -5.0, far], [5.0, -5.0, far], [-5.0, 5.0, far]], [[5.0, 5.0, far], [-5.0, 5.0, far], [5.0, -5.0, far]]], 8.0);
        for _ in 0..5 {
            w.follow_walls(dt, &near_wall);
        }
        assert!(w.cam_dist.unwrap() < 3.92, "quickly in: {}", w.cam_dist.unwrap());
        w.follow_walls(dt, &wall);
        for _ in 0..10 {
            w.follow_walls(dt, &wall);
        }
        let near = w.cam_dist.unwrap();
        w.follow_walls(dt, &open);
        let d = w.cam_dist.unwrap();
        assert!(d > near && d < near + 0.5, "backs out slowly: {near} -> {d}");
        for _ in 0..90 {
            w.follow_walls(dt, &open);
        }
        assert!((w.cam_dist.unwrap() - CAM_DIST).abs() < 0.01);
    }

    /// A roll has a small object attack: barrels break, floors and sturdy walls (the Asylum
    /// courtyard floor o8510, ObjectParam hp/defense 999) don't.
    #[test]
    fn rolling_smashes_barrels_but_not_floors_or_walls() {
        let mut w = World::new(GameParams::default(), 30.0);
        let mut hero = actor::Hero::new([0.0, 0.0, 0.0], 0.0, Clips::default());
        hero.action = actor::Action::Roll;
        w.hero = Some((0, hero));
        let mk = |lo: [f32; 3], hi: [f32; 3], hp: f32, defense: f32| {
            let mut b = crate::dynamic::Breakable::new(0, "o", lo, hi, hp);
            b.defense = defense;
            b
        };
        w.breakables = vec![
            mk([0.2, 0.0, -0.4], [1.0, 1.0, 0.4], 1.0, 0.0),
            mk([-3.0, -0.3, -3.0], [3.0, 0.2, 3.0], 999.0, 999.0),
            mk([-1.0, 0.0, -0.8], [-0.2, 2.5, -0.6], 1.0, 90.0),
        ];
        w.resolve_hits(&[]);
        assert!(!w.breakables[0].intact(), "barrel");
        assert!(w.breakables[1].intact(), "floor");
        assert!(w.breakables[2].intact(), "wall");
        assert_eq!(w.broken, vec![0]);
    }

    /// DS1's Start menu leads to the inventory, equipment, gestures, status and Quit Game.
    #[test]
    fn a_new_character_knows_six_gestures_and_learns_the_rest_from_npcs() {
        let mut w = World::new(GameParams::default(), 30.0);
        w.hero = Some((0, actor::Hero::new([0.0; 3], 0.0, Clips::default())));
        w.progress.locked_gestures = crate::progress::TAUGHT_GESTURES;
        assert_eq!(w.known_gestures(), vec![0, 1, 3, 6, 8, 9], "Beckon, Point forward, Bow, Wave, Point up, Point down");
        w.toggle_gestures();
        w.start_menu_input(-1, false, false);
        assert_eq!(w.start_menu.unwrap().page, StartPage::Gestures(5), "the list wraps at its six rows");
        // Solaire's c1_66(7): Praise the Sun joins the list in DS1's order.
        w.talk_item(crate::talk::ItemRequest::Gesture(7));
        assert_eq!(w.known_gestures(), vec![0, 1, 3, 6, 7, 8, 9]);
        w.talk_item(crate::talk::ItemRequest::Gesture(7));
        assert_eq!(w.known_gestures().len(), 7, "learning twice changes nothing");
        // The testing kit knows every gesture.
        w.give_every_item();
        assert_eq!(w.known_gestures().len(), crate::actor::GESTURE_CLIPS.len());
    }

    #[test]
    fn start_menu_opens_pages_gestures_and_quit() {
        let mut w = World::new(GameParams::default(), 30.0);
        w.hero = Some((0, actor::Hero::new([0.0; 3], 0.0, Clips::default())));
        let open = |w: &mut World| w.start_menu = Some(StartMenu::default());
        open(&mut w);
        assert!(!w.start_menu_input(0, true, false));
        assert_eq!((w.start_menu, w.item_menu), (None, Some(0)), "Inventory");
        w.item_menu = None;
        open(&mut w);
        w.start_menu_input(1, false, false);
        w.start_menu_input(0, true, false);
        assert!(w.start_menu.is_none() && w.equip_menu.is_some(), "Equipment");
        w.equip_menu = None;
        open(&mut w);
        w.start_menu_input(2, false, false);
        w.start_menu_input(0, true, false);
        assert_eq!(w.start_menu.unwrap().page, StartPage::Status, "Status");
        w.start_menu_input(0, false, true);
        assert_eq!(w.start_menu.unwrap().page, StartPage::Top, "back steps out of Status");
        // Gestures: their own button, not a Start menu entry.
        w.start_menu = None;
        w.toggle_gestures();
        w.start_menu_input(-1, false, false);
        assert_eq!(w.start_menu.unwrap().page, StartPage::Gestures(crate::actor::GESTURE_CLIPS.len() - 1), "the gesture list wraps");
        w.start_menu_input(0, false, true);
        assert!(w.start_menu.is_none(), "back closes the gesture list");
        w.toggle_gestures();
        w.toggle_gestures();
        assert!(w.start_menu.is_none(), "the gesture button toggles");
        w.toggle_gestures();
        w.start_menu_input(0, true, false);
        assert!(w.start_menu.is_none(), "choosing a gesture closes the menu");
        // System holds Quit Game; the icons wrap left.
        open(&mut w);
        w.start_menu_input(-1, false, false);
        assert_eq!(START_ENTRIES[w.start_menu.unwrap().sel], "System");
        assert!(!w.start_menu_input(0, true, false));
        assert_eq!(w.start_menu.unwrap().page, StartPage::System(0));
        w.start_menu_input(0, false, true);
        assert_eq!(w.start_menu.unwrap().page, StartPage::Top, "back steps out of System");
        w.start_menu_input(0, true, false);
        assert!(w.start_menu_input(0, true, false), "Quit Game");
        open(&mut w);
        w.start_menu_input(0, false, true);
        assert!(w.start_menu.is_none(), "back closes the top page");
    }

    fn floor() -> Collider {
        Collider::new(
            vec![
                [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, -50.0]],
                [[50.0, 0.0, 50.0], [50.0, 0.0, -50.0], [-50.0, 0.0, 50.0]],
            ],
            8.0,
        )
    }

    fn clip(dur: f32) -> Clip {
        Clip { duration: dur, frame_duration: dur / 30.0, frames: 31, root_motion: vec![[0.0; 4]; 31], ..Default::default() }
    }

    fn window(id: u32, start: f32, end: f32, judge: i32) -> tae::Animation {
        let mut args = vec![0u8; 12];
        args[8..12].copy_from_slice(&judge.to_le_bytes());
        tae::Animation { id, events: vec![tae::Event { start, end, kind: 1, args }] }
    }

    /// One character used for both the hero and the enemy (no dummies -> fallback hit sphere).
    pub(crate) fn chr() -> Character {
        let mut c = Character { skeleton: Skeleton { name: "t".into(), bones: vec!["Master".into()], parents: vec![-1], ref_pose: vec![Qs::default()] }, ..Default::default() };
        for (n, d) in [("a00_0000", 2.0), ("a00_2000", 0.6), ("a00_2100", 2.6), ("a00_3000", 1.0)] {
            c.anims.insert(n, clip(d));
        }
        c.anims.taes.insert("a00".into(), tae::Tae { id: 0, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![window(3000, 0.3, 0.5, 100)] });
        c
    }

    #[test]
    fn item_menu_uses_soul_items() {
        use crate::gameparam::tests::table;
        use crate::inventory::{Item, ItemKind};
        let mut gp = GameParams::default();
        table(&mut gp, "EquipParamGoods", &["refId", "isConsume"], &[(400, &[3270.0, 1.0])]);
        table(&mut gp, "SpEffectParam", &["soul", "changeHpPoint"], &[(3270, &[200.0, 0.0])]);
        let mut w = World::new(gp, 60.0);
        w.inventory.add(Item { kind: ItemKind::Goods, id: 400, num: 2 });
        w.item_menu = Some(0);
        // A opens DS1's item menu on the item; A again takes its first entry, Use Item.
        w.item_menu_input(1, 0, true, false);
        assert_eq!(w.item_popup, Some(ItemPopup::Menu(0)));
        w.item_menu_input(0, 0, true, false);
        assert_eq!((w.progress.souls, w.inventory.count(ItemKind::Goods, 400), w.item_popup), (200, 1, None));
        for _ in 0..2 {
            w.item_menu_input(0, 0, true, false);
        }
        assert_eq!((w.progress.souls, w.inventory.items.len(), w.item_menu), (400, 0, Some(0)));
        w.item_menu_input(0, 0, false, true);
        assert_eq!(w.item_menu, None);
    }

    #[test]
    fn the_item_menu_drops_a_chosen_number_at_the_heros_feet() {
        use crate::gameparam::tests::table;
        use crate::inventory::{Item, ItemKind};
        let mut gp = GameParams::default();
        table(&mut gp, "EquipParamGoods", &["isDrop"], &[(380, &[1.0]), (2010, &[0.0])]);
        let mut chr = Character::default();
        let mut w = world(&mut chr, 100.0);
        w.params = gp;
        w.inventory.add(Item { kind: ItemKind::Goods, id: 380, num: 8 });
        w.inventory.add(Item { kind: ItemKind::Goods, id: 2010, num: 1 });
        w.item_menu = Some(0);
        w.item_menu_input(0, 0, true, false);
        w.item_menu_input(1, 0, false, false);
        assert_eq!(w.item_popup, Some(ItemPopup::Menu(1)));
        w.item_menu_input(0, 0, true, false);
        assert_eq!(w.item_popup, Some(ItemPopup::Drop { n: 1, ok: 0 }));
        // Down from 1 wraps to all 8 held (DS1's box), then down again: 7.
        w.item_menu_input(1, 0, false, false);
        assert_eq!(w.item_popup, Some(ItemPopup::Drop { n: 8, ok: 0 }));
        w.item_menu_input(1, 0, false, false);
        w.item_menu_input(0, 0, true, false);
        assert_eq!((w.inventory.count(ItemKind::Goods, 380), w.drops.len(), w.item_popup), (1, 1, None));
        assert_eq!((w.drops[0].items[0].0.num, w.drops[0].pos), (7, [0.0; 3]));
        // A key can't be dropped: the entry stays lit and nothing happens.
        let key = w.inventory.items.iter().position(|it| it.id == 2010).unwrap();
        w.item_menu = Some(key);
        w.item_menu_input(0, 0, true, false);
        w.item_menu_input(1, 0, false, false);
        w.item_menu_input(0, 0, true, false);
        assert_eq!((w.item_popup, w.inventory.count(ItemKind::Goods, 2010)), (Some(ItemPopup::Menu(1)), 1));
        // B steps back to the list, B again leaves.
        w.item_menu_input(0, 0, false, true);
        w.item_menu_input(0, 0, false, true);
        assert_eq!((w.item_popup, w.item_menu), (None, None));
    }

    #[test]
    fn change_order_moves_an_item_within_its_tab_and_reset_puts_it_back() {
        use crate::inventory::{Item, ItemKind};
        let mut w = World::new(GameParams::default(), 60.0);
        for id in [100, 200, 300] {
            w.inventory.add(Item { kind: ItemKind::Goods, id, num: 1 });
        }
        w.inventory.add(Item { kind: ItemKind::Goods, id: 1000, num: 1 });
        let ids = |w: &World| w.inventory.items.iter().map(|it| it.id).collect::<Vec<_>>();
        w.item_menu = Some(0);
        w.item_menu_input(0, 0, true, false);
        w.item_menu_input(2, 0, false, false);
        w.item_menu_input(0, 0, true, false);
        assert_eq!(w.item_popup, Some(ItemPopup::Move));
        // Down twice: 100 goes last of its tab and stops there, before the next tab's 1000.
        for _ in 0..3 {
            w.item_menu_input(1, 0, false, false);
        }
        w.item_menu_input(0, 0, true, false);
        assert_eq!((ids(&w), w.item_menu, w.item_popup), (vec![200, 300, 100, 1000], Some(2), None));
        // Reset Order asks on CANCEL; OK sorts and the cursor follows the item.
        w.item_menu_input(0, 0, true, false);
        w.item_menu_input(-1, 0, false, false);
        w.item_menu_input(0, 0, true, false);
        assert_eq!(w.item_popup, Some(ItemPopup::Reset { ok: 1 }));
        w.item_menu_input(0, 1, false, false);
        w.item_menu_input(0, 0, true, false);
        assert_eq!((ids(&w), w.item_menu), (vec![100, 200, 300, 1000], Some(0)));
    }

    pub(crate) fn world(chr: &mut Character, enemy_hp: f32) -> World {
        let mut w = World::new(GameParams::default(), 60.0);
        let clips = Clips { idle: Some(0), hit: Some(1), death: Some(2), attacks: vec![3], speed: [1.5, 3.7, 6.0], ..Default::default() };
        w.hero = Some((0, Hero::new([0.0, 0.0, 0.0], 0.0, clips)));
        w.spawn = ([0.0, 0.0, 0.0], 0.0);
        let stats = Stats { hp: enemy_hp, max_hp: enemy_hp, souls: 20, ..Default::default() };
        // Enemy 1.2 m in front of the hero (+Z), facing the hero.
        let npc = Npc::new(0, chr, "c2500_0000", [0.0, 0.0, 1.2], 0.0, 0.0, stats, &[0]);
        w.add_npc(npc, chr);
        w
    }

    fn run(w: &mut World, c: Controls, secs: f32, chr: &Character, col: &Collider) {
        for _ in 0..(secs * 60.0) as usize {
            w.tick(c, 1.0 / 60.0, &[chr], col);
        }
    }

    #[test]
    fn boss_flags_invincible_requests_and_no_flinch() {
        let mut c = chr();
        let mut w = world(&mut c, 100.0);
        let n = &mut w.npcs[0];
        n.invincible = true;
        n.hurt_poise(50.0, 0.0);
        assert_eq!(n.stats.hp, 100.0);
        n.ai_requests[1] = 7;
        assert_eq!(n.sense(None).event_request, [0, 7, 0, 0]);
        // Without a flinch clip a hit never cancels the attack in progress.
        n.invincible = false;
        n.clips.hit = None;
        n.state = actor::AiState::Attack;
        n.judge = Some(3);
        n.hurt_poise(10.0, 0.0);
        assert_eq!((n.stats.hp, n.state, n.judge), (90.0, actor::AiState::Attack, Some(3)));
    }

    #[test]
    fn hero_swing_damages_once_and_kill_gives_souls() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 1000.0);
        w.npcs[0].stats.hostile = false;
        run(&mut w, Controls::default(), 0.2, &c, &col);
        w.tick(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &[&c], &col);
        run(&mut w, Controls::default(), 0.7, &c, &col);
        let n = &w.npcs[0];
        let expected = 1000.0 - combat::damage(80.0, n.stats.def_phys);
        assert!((n.stats.hp - expected).abs() < 1e-3, "one hit per swing: {}", n.stats.hp);
        assert!(n.stats.hostile, "hit makes it hostile");
        // Keep it passive so it does not interrupt the hero's next swing.
        w.npcs[0].stats.hostile = false;
        w.npcs[0].stats.hp = 1.0;
        run(&mut w, Controls::default(), 1.0, &c, &col);
        w.tick(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &[&c], &col);
        run(&mut w, Controls::default(), 0.6, &c, &col);
        assert!(w.npcs[0].dead());
        assert_eq!(w.progress.souls, 20);
    }

    /// A sword hit sounds when it lands, and a kill's souls in the same frame as the death.
    #[test]
    fn hits_and_kills_make_their_sounds() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 1000.0);
        w.npcs[0].stats.hostile = false;
        w.npcs[0].stats.hp = 1.0;
        let mut cues = crate::audio::Cues::default();
        let mut heard = Vec::new();
        let mut blows = Vec::new();
        let mut tick = |w: &mut World, c2: Controls, heard: &mut Vec<&str>, blows: &mut Vec<String>| {
            w.tick(c2, 1.0 / 60.0, &[&c], &col);
            heard.extend(cues.update(crate::audio::Snap::of(w)).into_iter().map(|c| c.0));
            blows.extend(w.hit_sounds.drain(..).map(|h| h.0));
        };
        for _ in 0..12 {
            tick(&mut w, Controls::default(), &mut heard, &mut blows);
        }
        tick(&mut w, Controls { attack: true, ..Default::default() }, &mut heard, &mut blows);
        for _ in 0..36 {
            tick(&mut w, Controls::default(), &mut heard, &mut blows);
        }
        assert!(w.npcs[0].dead() && w.progress.souls == 20);
        // The blow by its materials (an iron cut into flesh), once; the kill's souls.
        assert_eq!(blows, ["z000000059"]);
        assert_eq!(heard, ["soul-suck"]);
    }

    /// Lock-on reaches as far as the camera row says: 15 m, 7 m in the dark ones (the Depths'
    /// LockCamParam 111).
    #[test]
    fn lock_on_reaches_as_far_as_the_camera_row() {
        let mut c = chr();
        let mut w = world(&mut c, 1000.0);
        let enemy = w.npcs[0].pos;
        w.hero.as_mut().unwrap().1.body.pos = [enemy[0], enemy[1], enemy[2] - 10.0];
        w.toggle_lock();
        assert_eq!(w.lock, Some(0), "10 m: within the default 15 m");
        w.toggle_lock();
        w.cam = CamParam { lock: 7.0, ..CamParam::DEFAULT };
        w.toggle_lock();
        assert_eq!(w.lock, None, "not within a dark row's 7 m");
    }

    /// A summoned phantom (Solaire before the Bell Gargoyles, say) is on the hero's side: it rises at its sign, goes for the enemy and its
    /// swings land (the kill's souls are the hero's); the enemy turns on it when it is the
    /// nearer; the hero's lock-on and swings pass it by. Sent home, it fades away; the hero's
    /// death sends it home too.
    #[test]
    fn a_summoned_phantom_fights_on_the_heros_side() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 1000.0);
        // The hero well back; the enemy (1.2 m ahead of the origin) faces the phantom.
        w.hero.as_mut().unwrap().1.body.pos = [0.0, 0.0, -6.0];
        let stats = Stats { hp: 2000.0, max_hp: 2000.0, hostile: false, ..Default::default() };
        let mut p = Npc::new(0, &mut c, "c0000_0004", [0.0, 0.0, 2.4], std::f32::consts::PI, 0.0, stats, &[0]);
        (p.ally, p.opacity) = (true, 0.0);
        w.add_npc(p, &c);
        assert_eq!(w.lockable(1, [0.0, 0.0, 2.0], LOCK_DIST), None, "no locking on to a phantom");
        assert!(w.lockable(0, [0.0, 0.0, 2.0], LOCK_DIST).is_some());
        let f = w.focus(Some(([0.0, 0.0, -6.0], 0.0, 1.0)));
        assert_eq!((f[0].map(|f| f.0), f[1].map(|f| f.0)), (Some([0.0, 0.0, 2.4]), Some([0.0, 0.0, 1.2])), "each faces the other");
        run(&mut w, Controls::default(), 6.0, &c, &col);
        let (e, p) = (&w.npcs[0], &w.npcs[1]);
        assert!(e.stats.hp < 1000.0, "the phantom's swings land: {}", e.stats.hp);
        assert!(p.stats.hp < 2000.0, "the enemy's land on it: {}", p.stats.hp);
        assert_eq!(p.opacity, actor::PHANTOM_OPACITY, "risen");
        assert_eq!((p.look().alpha, p.look().ash), (actor::PHANTOM_OPACITY, actor::PHANTOM_WHITE));
        assert_eq!(w.hero.as_ref().unwrap().1.hp, w.hero.as_ref().unwrap().1.max_hp, "the hero stayed out of it");
        // Its kill pays the hero.
        w.npcs[0].stats.hp = 1.0;
        run(&mut w, Controls::default(), 3.0, &c, &col);
        assert!(w.npcs[0].dead());
        assert_eq!(w.progress.souls, 20);
        // The hero's swing passes through it.
        let hp = w.npcs[1].stats.hp;
        w.hero.as_mut().unwrap().1.body.pos = [w.npcs[1].pos[0], 0.0, w.npcs[1].pos[2] - 1.2];
        w.tick(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &[&c], &col);
        run(&mut w, Controls::default(), 0.7, &c, &col);
        assert_eq!(w.npcs[1].stats.hp, hp);
        // Sent home: it fades and leaves.
        w.dismiss_phantoms();
        run(&mut w, Controls::default(), PHANTOM_FADE + 0.1, &c, &col);
        assert!(!w.npcs[1].enabled && !w.npcs[1].ally);
        // A reset (the hero died) sends a phantom home at once; its placement is untouched by
        // all that following.
        let mut q = w.npcs[1].clone();
        (q.ally, q.enabled) = (true, true);
        q.reset();
        assert!(!q.enabled && !q.ally && q.lead.is_none());
        assert_eq!(q.pos, [0.0, 0.0, 2.4]);
    }

    #[test]
    fn enemy_kills_hero_then_world_respawns_and_resets() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 50.0);
        w.hero.as_mut().unwrap().1.hp = 10.0;
        w.npcs[0].stats.hp = 20.0;
        w.progress.souls = 500;
        let start = w.hero.as_ref().unwrap().1.body.pos;
        let mut died = false;
        for _ in 0..600 {
            w.tick(Controls::default(), 1.0 / 60.0, &[&c], &col);
            if w.hero.as_ref().unwrap().1.dead() {
                died = true;
                break;
            }
        }
        assert!(died, "enemy state {:?}", w.npcs[0].state);
        run(&mut w, Controls::default(), RESPAWN_DELAY + 0.2, &c, &col);
        let h = &w.hero.as_ref().unwrap().1;
        assert!(!h.dead() && h.hp == h.max_hp);
        assert_eq!(w.deaths, 1);
        assert_eq!(w.npcs[0].stats.hp, 50.0, "enemies reset on death");
        // Souls dropped where the hero last stood; interacting there retrieves them.
        let b = w.progress.bloodstain.expect("bloodstain");
        assert_eq!((w.progress.souls, b.souls), (0, 500));
        assert!((b.pos[0] - start[0]).abs() < 2.0 && (b.pos[2] - start[2]).abs() < 2.0, "{:?}", b.pos);
        w.hero.as_mut().unwrap().1.body.pos = b.pos;
        w.tick(Controls { interact: true, ..Default::default() }, 1.0 / 60.0, &[&c], &col);
        assert_eq!((w.progress.souls, w.progress.bloodstain), (500, None));
        assert!(matches!(w.npcs[0].state, AiState::Idle | AiState::Chase | AiState::Attack));
    }

    #[test]
    fn hud_target_and_corpses() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 50.0);
        assert!(w.enemy_bars().is_empty());
        w.lock = Some(0);
        assert_eq!(w.enemy_bars().len(), 1, "locked on");
        w.lock = None;
        w.npcs[0].hurt(10.0);
        let bars = w.enemy_bars();
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].1, 0.8);
        let n = &w.npcs[0];
        assert_eq!(bars[0].0, [n.pos[0], n.pos[1] + n.stats.height + 0.3, n.pos[2]], "over its head");
        // Out of range: no bar.
        let far = w.hero.as_ref().unwrap().1.body.pos;
        w.hero.as_mut().unwrap().1.body.pos = [far[0] + ENEMY_BAR_RANGE + 5.0, far[1], far[2]];
        assert!(w.enemy_bars().is_empty());
        w.hero.as_mut().unwrap().1.body.pos = far;
        w.npcs[0].hurt(100.0);
        w.hero.as_mut().unwrap().1.body.pos = [30.0, 0.0, 30.0];
        run(&mut w, Controls::default(), 6.0, &c, &col);
        assert_eq!(w.instances().len(), 2, "the body stays (no fade keys)");
        assert!(w.enemy_bars().is_empty(), "no bar over a body");
    }

    fn status_params() -> GameParams {
        use crate::gameparam::tests::table;
        let mut gp = GameParams::default();
        // 5250: NPC poison (12 buildup, 4 HP/s for 180 s); 1302: Purple Moss cure.
        table(&mut gp, "SpEffectParam", &["effectEndurance", "motionInterval", "changeHpPoint", "poizonAttackPower"], &[(5250, &[180.0, 1.0, 4.0, 12.0]), (1302, &[0.0, 0.0, 0.0, -99999.0])]);
        table(&mut gp, "EquipParamGoods", &["refId", "isConsume"], &[(270, &[1302.0, 1.0])]);
        gp
    }

    #[test]
    fn poisoned_enemy_dies_away_from_the_fight_and_drops_souls() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 50.0);
        w.params = status_params();
        w.hero.as_mut().unwrap().1.body.pos = [30.0, 0.0, 30.0];
        let n = &mut w.npcs[0];
        n.stats.hostile = false;
        n.effects.resist = [10.0, 0.0, 0.0, 0.0];
        assert_eq!(w.apply_speffect(EffectTarget::Npc(0), 5250), Some(crate::speffect::Outcome::Triggered(crate::speffect::Status::Poison)));
        assert_eq!(w.npcs[0].stats.hp, 46.0, "first tick at once");
        assert_eq!(w.npcs[0].state, AiState::Idle, "status damage does not flinch");
        run(&mut w, Controls::default(), 5.05, &c, &col);
        assert!((w.npcs[0].stats.hp - 26.0).abs() < 1e-3, "{}", w.npcs[0].stats.hp);
        run(&mut w, Controls::default(), 8.0, &c, &col);
        assert!(w.npcs[0].dead());
        assert_eq!(w.progress.souls, 20, "status kills award souls");
        assert_eq!(w.apply_speffect(EffectTarget::Npc(5), 5250), None);
        assert_eq!(w.apply_speffect(EffectTarget::Hero, 4242), None);
    }

    #[test]
    fn poison_builds_on_the_hero_ticks_cures_and_clears_on_respawn() {
        use crate::inventory::{Item, ItemKind};
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 50.0);
        w.params = status_params();
        w.npcs[0].enabled = false;
        // Default hero resistance 30: three hits of 12 poison it.
        for _ in 0..2 {
            assert!(matches!(w.apply_speffect(EffectTarget::Hero, 5250), Some(crate::speffect::Outcome::Built(..))));
        }
        let hp0 = w.hero.as_ref().unwrap().1.hp;
        assert_eq!(w.apply_speffect(EffectTarget::Hero, 5250), Some(crate::speffect::Outcome::Triggered(crate::speffect::Status::Poison)));
        run(&mut w, Controls::default(), 2.05, &c, &col);
        let h = &w.hero.as_ref().unwrap().1;
        assert!((hp0 - h.hp - 12.0).abs() < 1e-3, "ticks at 0, 1 and 2 s: {}", hp0 - h.hp);
        assert!(h.effects.afflicted(crate::speffect::Status::Poison) && h.action != actor::Action::Hit);
        // Purple Moss cures it.
        w.inventory.add(Item { kind: ItemKind::Goods, id: 270, num: 1 });
        assert!(w.use_item(270));
        assert_eq!(w.inventory.count(ItemKind::Goods, 270), 0);
        let hp1 = w.hero.as_ref().unwrap().1.hp;
        run(&mut w, Controls::default(), 2.0, &c, &col);
        assert_eq!(w.hero.as_ref().unwrap().1.hp, hp1, "cured");
        // Poison can kill; respawn clears every effect.
        w.hero.as_mut().unwrap().1.hp = 5.0;
        for _ in 0..3 {
            w.apply_speffect(EffectTarget::Hero, 5250);
        }
        run(&mut w, Controls::default(), 1.1, &c, &col);
        assert!(w.hero.as_ref().unwrap().1.dead());
        run(&mut w, Controls::default(), RESPAWN_DELAY, &c, &col);
        let h = &w.hero.as_ref().unwrap().1;
        assert!(!h.dead() && h.effects.idle());
    }

    #[test]
    fn dying_away_from_the_bonfire_map_travels_back() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 50.0);
        w.npcs[0].enabled = false;
        w.map = "m10_01_00_00".into();
        assert_eq!(w.respawn_trip(), None);
        let home = Home { map: "m10_02_00_00".into(), pos: [5.0, 0.0, 5.0], facing: 1.0 };
        w.set_home(Some(home.clone()));
        assert_eq!(w.spawn, ([5.0, 0.0, 5.0], 1.0));
        w.hero.as_mut().unwrap().1.hurt(f32::MAX);
        run(&mut w, Controls::default(), RESPAWN_DELAY + 0.1, &c, &col);
        assert_eq!(w.deaths, 1);
        assert_eq!(w.respawn_trip(), Some(home.clone()), "bonfire in another map");
        assert_eq!(w.respawn_trip(), None, "once per death");
        // Same map: the respawn already happened in place.
        w.map = home.map.clone();
        w.hero.as_mut().unwrap().1.hurt(f32::MAX);
        run(&mut w, Controls::default(), RESPAWN_DELAY + 0.1, &c, &col);
        assert_eq!(w.respawn_trip(), None);
        let p = w.hero.as_ref().unwrap().1.body.pos;
        assert!((p[0] - 5.0).abs() < 0.5 && (p[2] - 5.0).abs() < 0.5, "{p:?}");
    }

    #[test]
    fn shop_menu_buys_with_souls_and_closes() {
        use crate::gameparam::tests::table;
        use crate::inventory::ItemKind;
        let mut gp = GameParams::default();
        table(&mut gp, "ShopLineupParam", &["equipId", "value", "equipType", "eventFlag", "sellQuantity"], &[(1100, &[106.0, 100.0, 3.0, 11017020.0, 1.0]), (1101, &[280.0, 500.0, 3.0, -1.0, -1.0])]);
        let mut w = World::new(gp, 60.0);
        let mut flags = crate::talk::Flags::new();
        w.progress.souls = 300;
        w.open_shop(1100, 1199, &flags);
        assert_eq!(w.shop.as_ref().map(|m| m.rows.len()), Some(2));
        let ask = |w: &World| w.shop.as_ref().unwrap().ask;
        let note = |w: &World| w.shop.as_ref().unwrap().note;
        assert!(w.shop_input(1, 0, true, false, &mut flags));
        assert_eq!((note(&w), ask(&w)), (Some(INSUFFICIENT_SOULS), None), "no question");
        // The notice holds the input until A or B, which only dismiss it.
        assert!(w.shop_input(-1, 0, false, false, &mut flags));
        assert_eq!(w.shop.as_ref().unwrap().sel, 1, "held");
        assert!(w.shop_input(0, 0, false, true, &mut flags));
        assert_eq!((note(&w), w.shop.is_some()), (None, true));
        // "Purchase for 100 souls?" opens on CANCEL, which buys nothing; B backs out to the list.
        assert!(w.shop_input(-1, 0, true, false, &mut flags));
        assert_eq!((ask(&w), w.progress.souls), (Some(1), 300), "asked first, on CANCEL");
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!((ask(&w), w.progress.souls), (None, 300), "CANCEL");
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert!(w.shop_input(0, 0, false, true, &mut flags), "B closes the question, not the shop");
        assert_eq!((ask(&w), w.progress.souls), (None, 300));
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert!(w.shop_input(0, -1, false, false, &mut flags));
        assert_eq!(ask(&w), Some(0), "left: OK");
        // Its stock is one: up and down hold the number at 1.
        assert!(w.shop_input(-1, 0, false, false, &mut flags));
        assert_eq!(w.shop.as_ref().unwrap().qty, 1);
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!((w.progress.souls, w.inventory.count(ItemKind::Goods, 106)), (200, 1), "OK buys");
        // Its one in stock sold, the row leaves the list, now and when the shop opens again.
        assert_eq!((w.shop.as_ref().unwrap().rows.len(), note(&w)), (1, None));
        assert!(!w.shop_input(0, 0, false, true, &mut flags));
        assert!(w.shop.is_none());
        w.open_shop(1100, 1199, &flags);
        assert_eq!(w.shop.as_ref().map(|m| m.rows.iter().map(|r| r.row).collect::<Vec<_>>()), Some(vec![1101]));
    }

    /// DS1's number in "Purchase for N souls?" (part 3, 24:50-24:58, Wooden Arrows at 3 with
    /// 525 souls): up counts up, down from 1 wraps to the most the souls cover (175), and OK
    /// buys that many; a limited stock counts down across visits and saves.
    #[test]
    fn the_purchase_number_wraps_and_buys_that_many() {
        use crate::gameparam::tests::table;
        use crate::inventory::ItemKind;
        let mut gp = GameParams::default();
        table(&mut gp, "ShopLineupParam", &["equipId", "value", "equipType", "eventFlag", "sellQuantity"], &[(1300, &[2001000.0, 3.0, 0.0, -1.0, -1.0]), (1301, &[312.0, 100.0, 3.0, 11017190.0, 4.0])]);
        table(&mut gp, "EquipParamGoods", &["maxNum"], &[(312, &[99.0])]);
        let mut w = World::new(gp, 60.0);
        let mut flags = crate::talk::Flags::new();
        w.progress.souls = 525;
        w.open_shop(1300, 1399, &flags);
        let qty = |w: &World| w.shop.as_ref().unwrap().qty;
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!(qty(&w), 1);
        for _ in 0..5 {
            assert!(w.shop_input(-1, 0, false, false, &mut flags));
        }
        assert_eq!(qty(&w), 6, "up: more");
        for _ in 0..6 {
            assert!(w.shop_input(1, 0, false, false, &mut flags));
        }
        assert_eq!(qty(&w), 175, "down from 1 wraps to the most");
        assert!(w.shop_input(-1, 0, false, false, &mut flags));
        assert_eq!(qty(&w), 1, "and up from the most to 1");
        for _ in 0..99 {
            assert!(w.shop_input(-1, 0, false, false, &mut flags));
        }
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!((w.progress.souls, w.inventory.count(ItemKind::Weapon, 2001000)), (525, 0), "CANCEL, where it opened");
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        for _ in 0..99 {
            assert!(w.shop_input(-1, 0, false, false, &mut flags));
        }
        assert!(w.shop_input(0, 1, false, false, &mut flags));
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!((w.progress.souls, w.inventory.count(ItemKind::Weapon, 2001000)), (225, 100), "100 for 300 (24:58)");
        // The stock of four: three now, the last later.
        w.progress.souls = 1000;
        assert!(w.shop_input(1, 0, true, false, &mut flags));
        assert_eq!(w.shop_max(&w.shop.as_ref().unwrap().rows[1]), 4);
        for _ in 0..2 {
            assert!(w.shop_input(-1, 0, false, false, &mut flags));
        }
        assert!(w.shop_input(0, -1, false, false, &mut flags));
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!((w.progress.bought(1301), w.inventory.count(ItemKind::Goods, 312), w.shop.as_ref().unwrap().rows.len()), (3, 3, 2), "one left in the list");
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert!(w.shop_input(-1, 0, false, false, &mut flags));
        assert_eq!(w.shop.as_ref().unwrap().qty, 1, "one left: no more to choose");
        assert!(w.shop_input(0, -1, false, false, &mut flags));
        assert!(w.shop_input(0, 0, true, false, &mut flags));
        assert_eq!((w.progress.bought(1301), crate::event::flag(&flags, 11017190)), (4, true));
        assert_eq!(w.shop.as_ref().unwrap().rows.len(), 1, "sold out, gone");
    }

    #[test]
    fn usable_item_slots_cycle_the_filled_ones_and_menus_turn_pages() {
        use crate::equip::{Cell, ESTUS};
        use crate::inventory::{Item, ItemKind};
        let mut c = chr();
        let mut w = world(&mut c, 50.0);
        w.hero.as_mut().unwrap().1.estus.max = 5;
        for id in [400, 500] {
            w.inventory.add(Item { kind: ItemKind::Goods, id, num: 1 });
        }
        // D-pad down goes through the filled slots only, in slot order.
        w.equipment.items = [ESTUS, -1, 400, -1, 500];
        assert_eq!(w.quick_items(), [ESTUS, 400, 500]);
        w.cycle_quick();
        assert_eq!(w.quick_item(), 400);
        w.cycle_quick();
        w.cycle_quick();
        assert_eq!(w.quick_item(), ESTUS);
        // Remove (X) empties a slot, and the item in use falls back to the first filled one;
        // an item used up leaves its slot empty too.
        w.equipment.quick = 400;
        w.put(Cell::Quick(2), -1);
        assert_eq!(w.quick_item(), ESTUS);
        w.inventory.remove(ItemKind::Goods, 500, 1);
        assert_eq!((w.quick_items(), w.held(Cell::Quick(4))), (vec![ESTUS], -1));
        // No Estus Flask yet: nothing to use.
        w.hero.as_mut().unwrap().1.estus.max = 0;
        assert_eq!(w.quick_item(), -1);
        // Ammo slots hold weapons the hero carries.
        w.inventory.add(Item { kind: ItemKind::Weapon, id: 2000000, num: 30 });
        w.put(Cell::Arrow(1), 2000000);
        assert_eq!((w.equipment.ammo, w.held(Cell::Arrow(1)), w.held(Cell::Bolt(0))), ([-1, 2000000, -1, -1], 2000000, -1));
        // LB / RB from the equipment grid: Status, System, then round to the inventory; Y
        // turns the status column's three pages.
        w.equip_menu = Some(EquipMenu::default());
        assert!(w.switch_page(1));
        assert_eq!(w.menu_page(), Some(2));
        assert!(w.switch_page(1) && w.switch_page(1));
        assert_eq!((w.menu_page(), w.item_menu, w.equip_menu.is_none()), (Some(0), Some(0), true));
        assert!(w.switch_page(-1));
        assert_eq!(w.menu_page(), Some(3));
        w.start_menu = None;
        assert!(!w.switch_page(1), "no menu open");
        w.equip_menu = Some(EquipMenu { pick: Some((vec![1], 0)), ..Default::default() });
        assert!(!w.switch_page(1), "not from the item list");
        w.toggle_status();
        assert_eq!(w.status_page, 1);
        w.toggle_status();
        w.toggle_status();
        assert_eq!(w.status_page, 0);
    }

    #[test]
    fn levelling_up_raises_the_base_defences() {
        use crate::gameparam::tests::table;
        let mut c = chr();
        let mut w = world(&mut c, 50.0);
        w.params = crate::equip::tests::params();
        // CalcCorrectGraph 102 (the game's row): 10 at 80, 120 at 160.
        let f: Vec<String> = ["stageMaxVal", "stageMaxGrowVal", "adjPt_maxGrowVal"].iter().flat_map(|k| (0..5).map(move |i| format!("{k}{i}"))).collect();
        let f: Vec<&str> = f.iter().map(|s| s.as_str()).collect();
        table(&mut w.params, "CalcCorrectGraph", &f, &[(102, &[1.0, 80.0, 160.0, 260.0, 800.0, 10.0, 10.0, 120.0, 170.0, 200.0, 1.0, -1.1, -1.2, 1.0, 1.0])]);
        w.progress.attrs = [10, 12, 11, 12, 9, 12, 10, 8]; // the SL 1 Pyromancer: sum 84
        w.apply_progress();
        let def = |w: &World| w.hero.as_ref().unwrap().1.def;
        let before = def(&w);
        assert!((w.base_def[0] - 20.2).abs() < 0.1, "{:?}", w.base_def);
        w.progress.attrs[4] = 12; // three levels into Dexterity, as in the video (12:58)
        w.apply_progress();
        assert!((def(&w) - before - 4.5).abs() < 0.1, "{before} -> {}", def(&w));
    }

    #[test]
    fn equipment_sets_defence_guard_residents_and_roll_and_the_menu_swaps_it() {
        use crate::gameparam::tests::table;
        use crate::inventory::ItemKind;
        let mut c = chr();
        let mut w = world(&mut c, 50.0);
        w.params = crate::equip::tests::params();
        // Havel's Ring: equip load x1.5. 6200: +10% damage cut on the chest armour.
        table(&mut w.params, "SpEffectParam", &["effectEndurance", "equipWeightChangeRate", "neutralDamageCutRate"], &[(2000, &[-1.0, 1.5, 1.0]), (6200, &[-1.0, 1.0, 0.9])]);
        w.progress.attrs[crate::progress::END] = 12; // load 52, x1.5 = 78
        w.equipment = crate::equip::Equipment::from_class(&w.params, 3000);
        for it in w.equipment.items() {
            w.inventory.add(it);
        }
        w.apply_equipment();
        let h = &w.hero.as_ref().unwrap().1;
        // The armour's defences on top of the base ones.
        let b = w.base_def;
        assert_eq!((w.weapon, h.max_poise, h.poise), (201000, 22.0, 22.0));
        assert!((h.def - b[0] - 62.0).abs() < 1e-3, "{}", h.def);
        for (d, want) in h.def_elem.iter().zip([b[1] + 32.0, b[2] + 38.0, b[3] + 22.0]) {
            assert!((d - want).abs() < 1e-3, "{:?}", h.def_elem);
        }
        assert_eq!(h.effects.resist, [57.0, 30.0, 63.0, 30.0]);
        assert_eq!(h.guard.map(|g| g.cut), Some(100.0));
        assert_eq!(h.effects.resident_ids(), [2000, 6200]);
        assert_eq!(h.effects.mods().dmg_cut, 0.9);
        // 20.5 / 78 = 26%: mid roll.
        assert_eq!(w.load, [20.5, 78.0]);
        assert_eq!(w.update_load(), 1);
        // Menu: slot 6 (Ring 1: the grid's bottom row, fifth cell) -> take the ring off: load
        // 52, 39% (still mid); resident gone.
        w.equip_menu = Some(EquipMenu::default());
        assert!(w.equip_input(2, 4, false, false));
        assert_eq!(w.equip_menu.as_ref().map(|m| (m.cell, m.slot)), Some(((2, 4), 6)));
        assert!(w.equip_input(0, 0, true, false));
        assert_eq!(w.equip_menu.as_ref().unwrap().pick, Some((vec![100], 0)));
        // Toggle Display (X) on a ring: no figures page, so list -> description -> list.
        let view = |w: &mut World| {
            w.equip_input_remove(0, 0, false, false, true);
            w.equip_menu.as_ref().unwrap().view
        };
        assert_eq!((view(&mut w), view(&mut w)), (2, 0));
        // Back to the grid, and DS1's Remove (X) takes the ring off.
        assert!(w.equip_input(0, 0, false, true));
        assert!(w.equip_input_remove(0, 0, false, false, true));
        assert_eq!(w.equipment.ids[6], -1);
        assert!(w.equip_changed);
        assert_eq!((w.load[1], w.hero.as_ref().unwrap().1.effects.resident_ids()), (52.0, vec![6200]));
        // Take off the chest: 9.5 / 52 = 18%, light roll. Back out of a pick without changes.
        assert!(w.equip(3, -1));
        assert_eq!(w.equipment.ids[3], 901000, "bare body");
        assert_eq!(w.update_load(), 0);
        assert!((w.hero.as_ref().unwrap().1.def - w.base_def[0] - 22.0).abs() < 1e-3, "the rest of the armour");
        // The chest's list: list -> figures -> description -> list.
        assert!(w.equip_input(0, -3, true, false));
        assert_eq!((view(&mut w), view(&mut w), view(&mut w)), (1, 2, 0));
        assert!(w.equip_input(1, 0, false, true));
        assert_eq!(w.equip_menu, Some(EquipMenu { cell: (2, 1), slot: 3, ..Default::default() }));
        // DS1's Remove (X) on the grid: the helmet comes off.
        assert!(!crate::equip::is_bare(2, w.equipment.ids[2]));
        assert!(w.equip_input_remove(0, -1, false, false, true));
        assert!(crate::equip::is_bare(2, w.equipment.ids[2]));
        // The usable-item row is shown but has no list yet.
        assert!(w.equip_input(-2, 3, true, false));
        assert_eq!(w.equip_menu.as_ref().map(|m| (m.at(), m.pick.is_none())), Some((crate::equip::Cell::Quick(1), true)));
        assert!(!w.equip_input(0, 0, false, true) && w.equip_menu.is_none());
        // Not owned or does not fit.
        assert!(!w.equip(2, 211000) && !w.equip(crate::equip::SLOTS, -1));
        w.inventory.remove(ItemKind::Protector, 211000, 1);
        assert!(!w.equip(3, 211000));
        // Empty right hand: Fists.
        assert!(w.equip(crate::equip::RIGHT, -1));
        assert_eq!(w.weapon, 900000);
        // Overloaded: 20.5 / 10.
        w.load[0] = 100.0;
        assert_eq!(w.update_load(), 3);
        assert!(w.hero.as_ref().unwrap().1.overloaded);
    }

    #[test]
    fn hero_cannot_walk_through_an_enemy() {
        let mut c = chr();
        let col = floor();
        let mut w = world(&mut c, 50.0);
        w.npcs[0].stats.hostile = false;
        w.npcs[0].pos = [0.0, 0.0, 0.5];
        run(&mut w, Controls::default(), 0.1, &c, &col);
        let (h, n) = (w.hero.as_ref().unwrap().1.body.pos, w.npcs[0].pos);
        let d = ((h[0] - n[0]).powi(2) + (h[2] - n[2]).powi(2)).sqrt();
        assert!(d > 0.79, "bodies pushed apart: {d}");
    }
}
