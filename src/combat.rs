//! Combat rules from GameParam: NPC stats, attack lookup and damage, hit volumes.
//!
//! Attack chain (verified against the PTDE params):
//! TAE event type 1 carries a behaviour judge id (arg 2) ->
//! player: `BehaviorParam_PC[100000000 + weapon.behaviorVariationId * 1000 + judge]`,
//! NPC: `BehaviorParam[200000000 + NpcParam.behaviorVariationId * 1000 + judge]` ->
//! `refId` into `AtkParam_Pc` / `AtkParam_Npc` (hit spheres on dummy polys, attack power).
//!
//! Player attack rating: EquipParamWeapon base damage x ReinforceParamWeapon
//! rates (row `reinforceTypeId + upgrade level`), plus attribute scaling: `correctStrength` /
//! `correctAgility` (physical) and `correctMagic` / `correctFaith` (magic), each times the
//! upgrade's `correct*Rate` and the CalcCorrectGraph curve (row `correctType`) at the attribute.
//! Physical, magic, fire and lightning damage are reduced by their own defences and summed.
//!
//! Inferred (not confirmed against the original's equipment screen): the CalcCorrectGraph row
//! is the weapon's `correctType` for all four attributes, and the scaling bonus is
//! `base x correct x graph(attribute) / 100` (Warrior Longsword: 80 -> 92.6).
use crate::gameparam::GameParams;

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub hp: f32,
    pub max_hp: f32,
    pub def_phys: f32,
    /// Magic, fire and lightning defence (NpcParam def_mag/def_fire/def_thunder).
    pub def_elem: [f32; 3],
    /// Hit capsule.
    pub radius: f32,
    pub height: f32,
    /// Turn speed in rad/s.
    pub turn_rate: f32,
    pub variation: i64,
    /// Added to animation ids (variants using another clip set, e.g. +10000 -> a01_).
    pub anim_offset: i64,
    pub hostile: bool,
    /// NpcParam teamType 1: bosses (souls are awarded by their map event, not getSoul).
    pub boss: bool,
    pub souls: i64,
    /// NpcParam itemLotId_1..6: drops rolled on death.
    pub item_lots: Vec<i64>,
    /// NpcParam spEffectID0..7: always-on effects (the mimic's closed chest 5421).
    pub resident: Vec<i64>,
    /// Talk script id (`t{id}.esd`), 0 = none.
    pub talk_id: i64,
    /// Senses (NpcThinkParam): sight range, full horizontal sight cone (radians), hearing
    /// range (omnidirectional) and how far from home a fight may drag the NPC.
    pub eye_dist: f32,
    pub eye_ang: f32,
    pub ear_dist: f32,
    pub leash: f32,
    /// A sensed target closer than this starts a fight (NpcThinkParam BattleStartDist).
    pub battle_start: f32,
    /// Poise (NpcParam superArmorDurability; 0 = every hit staggers).
    pub poise: f32,
    pub max_poise: f32,
    /// Lua battle goal (NpcThinkParam battleGoalID, 0 = none) and its near/mid/far/out
    /// distances.
    pub battle_goal: i32,
    pub think_dists: [f32; 4],
    /// Poison/toxic/bleed/curse gauge sizes (NpcParam resist_*; 0 = immune, 999 = practically).
    pub resist: [f32; 4],
    /// The model's display masks at the start (NpcParam modelDispMask0..15, bit n shows the
    /// `#nn#` materials); None: all shown.
    pub disp_mask: Option<u64>,
    /// How much of a hit's push it shrugs off, in % (NpcParam knockbackRate): 0 for hollows and
    /// most enemies, 100 for the Black Knights, the Titanite Demon and the heaviest bosses, in
    /// between for big ones (Taurus-sized 50, 238000/241000 25). Read as a resistance because
    /// the heavy rows are the ones at 100. NpcParam moveType 1 bodies take none: the Hydra
    /// (rate 0, weight 1500, rooted in its lake) and four others that resist 80-100 anyway.
    pub knockback_resist: f32,
    /// What a blow on it sounds like (NpcParam `material`, [`HitSound`]): 59 flesh for the
    /// hollows, 56/57 armour, 74 bone.
    pub material: i64,
}

impl Default for Stats {
    fn default() -> Stats {
        Stats {
            hp: 100.0,
            max_hp: 100.0,
            def_phys: 50.0,
            def_elem: [50.0; 3],
            radius: 0.4,
            height: 1.6,
            turn_rate: std::f32::consts::PI,
            variation: -1,
            anim_offset: 0,
            hostile: true,
            boss: false,
            souls: 0,
            item_lots: Vec::new(),
            resident: Vec::new(),
            talk_id: 0,
            eye_dist: 12.0,
            eye_ang: std::f32::consts::TAU,
            ear_dist: 0.0,
            leash: 30.0,
            battle_start: f32::INFINITY,
            poise: 0.0,
            max_poise: 0.0,
            battle_goal: 0,
            think_dists: [1.5, 3.5, 10.0, 20.0],
            resist: [0.0; 4],
            disp_mask: None,
            knockback_resist: 0.0,
            material: FLESH_MATERIAL,
        }
    }
}

/// Distances of 9998+ in NpcThinkParam mean "unlimited".
const THINK_UNLIMITED: f32 = 9998.0;

/// Applies an MSB think id's NpcThinkParam senses (no-op when the row is missing).
pub fn apply_think(gp: &GameParams, think_id: i64, s: &mut Stats) {
    let Some(id) = gp.resolve("NpcThinkParam", think_id) else { return };
    let f = |k: &str| gp.float("NpcThinkParam", id, k);
    if let Some(e) = f("eye_dist").filter(|&e| e >= 0.0) {
        s.eye_dist = e;
    }
    if let Some(a) = f("eye_angY").filter(|&a| a > 0.0) {
        s.eye_ang = a.min(360.0).to_radians();
    }
    if let Some(e) = f("ear_dist").filter(|&e| e >= 0.0) {
        s.ear_dist = e;
    }
    if let Some(l) = f("maxBackhomeDist").filter(|&l| l > 0.0) {
        s.leash = if l >= THINK_UNLIMITED { f32::INFINITY } else { l };
    }
    if let Some(b) = f("BattleStartDist").filter(|&b| b > 0.0) {
        s.battle_start = if b >= THINK_UNLIMITED { f32::INFINITY } else { b };
    }
    s.battle_goal = gp.int("NpcThinkParam", id, "battleGoalID").unwrap_or(0) as i32;
    for (k, n) in ["nearDist", "midDist", "farDist", "outDist"].iter().enumerate() {
        if let Some(v) = f(n).filter(|&v| v > 0.0) {
            s.think_dists[k] = v;
        }
    }
}

/// DS1 max HP from Vitality.
pub fn hp_from_vit(vit: i64) -> f32 {
    crate::progress::max_hp(vit)
}

/// NpcParam teamType values (from their use across all 556 DS1 rows): 0 enemies, 1 bosses
/// (Asylum/Stray demon, Taurus, Gaping Dragon, Quelaag...), 2 friendly human NPCs,
/// 6/7/9 hostile humans and summons. Only 2 leaves the player alone.
const FRIENDLY_TEAMS: [i64; 1] = [2];
const BOSS_TEAM: i64 = 1;

/// Stats of an MSB enemy from NpcParam (with CharaInitParam for human NPCs).
pub fn npc_stats(gp: &GameParams, npc_param: i64, talk_id: i64, chara_init: i64) -> Stats {
    let mut s = Stats { talk_id: talk_id.max(0), ..Stats::default() };
    let Some(id) = gp.resolve("NpcParam", npc_param) else {
        crate::logln!("NpcParam {npc_param} missing: default stats");
        return s;
    };
    let f = |k: &str| gp.float("NpcParam", id, k);
    let hp = f("hp").unwrap_or(0.0);
    s.max_hp = if hp > 0.0 {
        hp
    } else {
        gp.resolve("CharaInitParam", chara_init).and_then(|c| gp.int("CharaInitParam", c, "baseVit")).map_or(100.0, hp_from_vit)
    };
    s.hp = s.max_hp;
    s.def_phys = f("def_phys").filter(|&d| d > 0.0).unwrap_or(50.0);
    s.def_elem = ["def_mag", "def_fire", "def_thunder"].map(|k| f(k).filter(|&d| d > 0.0).unwrap_or(50.0));
    s.radius = f("hitRadius").filter(|&r| r > 0.0).unwrap_or(0.4);
    s.height = f("hitHeight").filter(|&h| h > 0.0).unwrap_or(1.6);
    s.turn_rate = f("turnVellocity").filter(|&t| t > 0.0).map_or(s.turn_rate, f32::to_radians);
    s.variation = gp.int("NpcParam", id, "behaviorVariationId").unwrap_or(-1);
    s.anim_offset = gp.int("NpcParam", id, "animIdOffset").unwrap_or(0);
    s.souls = gp.int("NpcParam", id, "getSoul").unwrap_or(0);
    s.item_lots = (1..=6).filter_map(|k| gp.int("NpcParam", id, &format!("itemLotId_{k}"))).filter(|&l| l > 0).collect();
    s.resident = (0..8).filter_map(|k| gp.int("NpcParam", id, &format!("spEffectID{k}"))).filter(|&e| e > 0).collect();
    s.max_poise = f("superArmorDurability").unwrap_or(0.0).max(0.0);
    s.poise = s.max_poise;
    let team = gp.int("NpcParam", id, "teamType").unwrap_or(0);
    s.hostile = talk_id <= 0 && !FRIENDLY_TEAMS.contains(&team);
    s.boss = team == BOSS_TEAM;
    s.resist = ["resist_poison", "resist_desease", "resist_blood", "resist_curse"].map(|k| f(k).unwrap_or(0.0).max(0.0));
    s.knockback_resist = if gp.int("NpcParam", id, "moveType") == Some(1) { 100.0 } else { f("knockbackRate").unwrap_or(0.0).clamp(0.0, 100.0) };
    s.material = gp.int("NpcParam", id, "material").filter(|&m| m > 0).unwrap_or(FLESH_MATERIAL);
    let masks: Vec<(u32, i64)> = (0..32).filter_map(|k| Some((k, gp.int("NpcParam", id, &format!("modelDispMask{k}"))?))).collect();
    if !masks.is_empty() {
        s.disp_mask = Some(masks.iter().filter(|m| m.1 != 0).fold(0, |acc, m| acc | 1u64 << m.0));
    }
    // Human NPCs (c0000, the only MSB enemies with a CharaInitParam row): their NpcParam masks
    // are all 0, yet DS1 shows their faces. Their parts hide what the armour hides instead.
    if chara_init > 0 && gp.has("CharaInitParam", chara_init) {
        s.disp_mask = Some(!crate::character::armour_hidden(gp, &crate::equip::init_ids(gp, chara_init)));
    }
    s
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attack {
    pub phys: f32,
    /// Magic, fire and lightning damage.
    pub elem: [f32; 3],
    /// Hit sphere radius around the dummy polys.
    pub radius: f32,
    /// Dummy poly reference ids of the hit segment (-1 = unused).
    pub dummies: [i16; 2],
    /// Attacker's stamina cost (player attacks).
    pub stamina: f32,
    /// Stamina damage dealt to a guarding target (AtkParam atkStam).
    pub stam_dmg: f32,
    /// Poise damage (AtkParam atkSuperArmor).
    pub poise_dmg: f32,
    /// SpEffects applied to the victim on a hit (AtkParam spEffectId0..4, plus the weapon's
    /// spEffectBehaviorId0..2 for the player: poison, toxic, bleed).
    pub effects: Vec<i64>,
    /// Attack power against map objects (AtkParam atkObj); it breaks an object only when it
    /// exceeds the object's ObjectParam defense (barrels 0, crates 3, sturdy walls 90).
    pub obj: f32,
    /// How far the hit pushes its victim (AtkParam knockbackDist, m): Sen's blades 1.8, the
    /// Asylum boulder 1.8, the Burg's fires 0.45.
    pub knockback: f32,
    /// How the push plays out (s): held at full speed, then slowing to a stop. From the hit's
    /// damage level ([`knock_time`]).
    pub knock_time: (f32, f32),
    /// What the hit sounds like ([`HitSound`]).
    pub sound: HitSound,
}

/// What a hit sounds like: DS1 names its hit sounds (FEV events in `frpg_main`)
/// `z00{material}{0}{kind}{size}{target:03}` ([`HitSound::event`]):
/// - `material`, the attack's (AtkParam `atkMaterial`; 255 on the player's swings: the
///   weapon's EquipParamWeapon `atkMaterial`): 0 iron, 2 wood, 3 flesh (fists, claws),
///   5 energy (magic), 6 none;
/// - `kind`: 0 a cut, 1 a stab, 2 a blow. AtkParam `atkType` is 0 slash, 1 strike (clubs,
///   fists), 2 thrust (rapiers, the straight swords' R2), so 1 and 2 swap;
/// - `size`: AtkParam `atkSize` (0 small, 1 large);
/// - the target's material: NpcParam `material` (59 flesh, 56/57 armour, 74 bone), the
///   hero's armour (EquipParamProtector `defenseMaterial`), a shield (EquipParamWeapon
///   `defMaterial`), the map's collision (1-9 stone, wood, iron; 20/21 water).
/// - The digit after `material` is 2 for a weapon bouncing off a wall ("wall_large").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HitSound {
    pub material: u8,
    pub kind: u8,
    pub size: u8,
}

/// The flesh material: a target without its own (the hero without armour on).
pub const FLESH_MATERIAL: i64 = 59;

impl HitSound {
    /// The hit sound of AtkParam row `r` of `table`; `weapon` stands in where the row defers
    /// to it (material 255: the player's swings).
    pub fn of(gp: &GameParams, table: &str, r: i64, weapon: Option<i64>) -> HitSound {
        let field = |k: &str| gp.int(table, r, k).filter(|v| (0..255).contains(v));
        let material = field("atkMaterial").or_else(|| weapon.and_then(|w| gp.resolve("EquipParamWeapon", w)).and_then(|w| gp.int("EquipParamWeapon", w, "atkMaterial"))).unwrap_or(0);
        let kind = match field("atkType").unwrap_or(0) {
            1 => 2,
            2 => 1,
            _ => 0,
        };
        HitSound { material: material.clamp(0, 9) as u8, kind, size: field("atkSize").unwrap_or(0).clamp(0, 1) as u8 }
    }

    /// The FEV event of this hit on a target of material `target` (`z000000059`: an iron cut
    /// into flesh, "iron-cut-meat").
    pub fn event(&self, target: i64) -> String {
        format!("z00{}0{}{}{:03}", self.material, self.kind, self.size, target.clamp(0, 999))
    }
}

/// Object attack of attacks without param data (most player swings have 20-40).
pub const DEFAULT_OBJ_ATK: f32 = 20.0;

/// A push's timing where the data has none: no hold, slowing evenly to a stop over 0.35 s.
pub const DEFAULT_KNOCK_TIME: (f32, f32) = (0.0, 0.35);

/// KnockBackParam's fields for the AtkParam damage levels whose meaning the rows' push
/// distances bear out: 1 small (0.45-0.6 m), 2 medium (1.0), 3 large (1.8), 8 minimum (0.2),
/// 9 uppercut (4-6), 5 push (every level-5 row shoves 1.37-2.5 m, and 49 of the 109 do no
/// damage at all, the Asylum Demon's shockwave 223001 among them). The blow levels have no times (DS1
/// plays its blow-away clips instead); which of 4, 6, 7 and 10 those are isn't settled
/// yet.
const KNOCK_LEVELS: [(i64, &str); 6] = [(1, "damage_S"), (2, "damage_M"), (3, "damage_L"), (5, "damage_Push"), (8, "damage_Min"), (9, "damage_Uppercut")];

/// How AtkParam row `r` of `table` pushes (hold, slow-down; s): KnockBackParam row 0 (every
/// NpcParam's knockbackParamId) for its dmgLevel, e.g. small 0.01 + 0.15, large 0.05 + 1.0.
/// [`DEFAULT_KNOCK_TIME`] for other levels.
pub fn knock_time(gp: &GameParams, table: &str, r: i64) -> (f32, f32) {
    let level = gp.int(table, r, "dmgLevel").unwrap_or(0);
    KNOCK_LEVELS
        .iter()
        .find(|l| l.0 == level)
        .and_then(|(_, f)| Some((gp.float("KnockBackParam", 0, &format!("{f}_ContTime"))?.max(0.0), gp.float("KnockBackParam", 0, &format!("{f}_DecTime"))?.max(0.0))))
        .filter(|t| t.0 + t.1 > 0.0)
        .unwrap_or(DEFAULT_KNOCK_TIME)
}

impl Attack {
    pub fn new(phys: f32, radius: f32, dummies: [i16; 2]) -> Attack {
        Attack { phys, elem: [0.0; 3], radius, dummies, stamina: 0.0, stam_dmg: 0.0, poise_dmg: 0.0, effects: Vec::new(), obj: DEFAULT_OBJ_ATK, knockback: 0.0, knock_time: DEFAULT_KNOCK_TIME, sound: HitSound::default() }
    }
}

const ATK_EFFECTS: [&str; 5] = ["spEffectId0", "spEffectId1", "spEffectId2", "spEffectId3", "spEffectId4"];
const WEAPON_EFFECTS: [&str; 3] = ["spEffectBehaviorId0", "spEffectBehaviorId1", "spEffectBehaviorId2"];

/// Guarding properties of a shield/weapon (EquipParamWeapon).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guard {
    /// Physical damage absorbed while blocking, percent (physGuardCutRate).
    pub cut: f32,
    /// Magic, fire and lightning absorption, percent (mag/fire/thunGuardCutRate).
    pub elem_cut: [f32; 3],
    /// Stability: percent of the attack's stamina damage negated (staminaGuardDef).
    pub stability: f32,
    pub parry: bool,
    /// What a blow on it sounds like (EquipParamWeapon `defMaterial`, [`HitSound`]).
    pub material: i64,
}

pub fn guard_of(gp: &GameParams, weapon: i64) -> Option<Guard> {
    let w = gp.resolve("EquipParamWeapon", weapon)?;
    let f = |k: &str| gp.float("EquipParamWeapon", w, k);
    (gp.int("EquipParamWeapon", w, "enableGuard") == Some(1)).then(|| Guard {
        cut: f("physGuardCutRate").unwrap_or(0.0).clamp(0.0, 100.0),
        elem_cut: ["magGuardCutRate", "fireGuardCutRate", "thunGuardCutRate"].map(|k| f(k).unwrap_or(0.0).clamp(0.0, 100.0)),
        stability: f("staminaGuardDef").unwrap_or(0.0).clamp(0.0, 100.0),
        parry: gp.int("EquipParamWeapon", w, "enableParry") == Some(1),
        material: gp.int("EquipParamWeapon", w, "defMaterial").filter(|&m| m > 0).unwrap_or(FLESH_MATERIAL),
    })
}

/// A blocked hit: (HP damage, stamina loss). Stability reduces the stamina damage by its
/// percentage; the shield's cut rates absorb their share of each damage type.
pub fn guarded(atk: &Attack, def: f32, def_elem: [f32; 3], g: &Guard) -> (f32, f32) {
    let hp = damage(atk.phys, def) * (1.0 - g.cut / 100.0) + (0..3).map(|k| damage(atk.elem[k], def_elem[k]) * (1.0 - g.elem_cut[k] / 100.0)).sum::<f32>();
    let stam = atk.stam_dmg.max(atk.phys * 0.2) * (1.0 - g.stability / 100.0);
    (hp.max(0.0), stam.max(0.0))
}

/// Backstab/riposte from ThrowParam (player -> character model `def_chr`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throw {
    pub riposte: bool,
    pub dist: f32,
    /// Allowed facing difference between attacker and defender (degrees).
    pub ang: (f32, f32),
    /// Max angle between the attacker's facing and the direction to the defender.
    pub my_to_def: f32,
    pub y_range: (f32, f32),
    pub atk_anim: i64,
    pub def_anim: i64,
}

/// ThrowParam row for the player attacking model `def_chr` (e.g. 2500 = hollow):
/// throwType 0 = backstab, 8 = riposte. Rows without a match fall back to the
/// generic player-vs-player throws.
pub fn throw_for(gp: &GameParams, def_chr: i64, riposte: bool) -> Option<Throw> {
    const T: &str = "ThrowParam";
    let want = if riposte { 8 } else { 0 };
    let ids = gp.ids(T);
    let pick = |chr: i64| ids.iter().copied().find(|&id| gp.int(T, id, "AtkChrId") == Some(0) && gp.int(T, id, "DefChrId") == Some(chr) && gp.int(T, id, "throwType") == Some(want));
    let id = pick(def_chr).or_else(|| pick(0))?;
    let f = |k: &str| gp.float(T, id, k).unwrap_or(0.0);
    Some(Throw {
        riposte,
        dist: f("Dist"),
        ang: (f("DiffAngMin"), f("DiffAngMax")),
        my_to_def: f("diffAngMyToDef"),
        y_range: (f("lowerYRange"), f("upperYRange")),
        atk_anim: gp.int(T, id, "atkAnimId").unwrap_or(-1),
        def_anim: gp.int(T, id, "defAnimId").unwrap_or(-1),
    })
}

impl Throw {
    /// Whether an attacker at `a` facing `af` can throw a defender at `d` facing `df`.
    pub fn reachable(&self, a: [f32; 3], af: f32, d: [f32; 3], df: f32) -> bool {
        let (dx, dz) = (d[0] - a[0], d[2] - a[2]);
        let dist = (dx * dx + dz * dz).sqrt();
        let dy = d[1] - a[1];
        let to_def = crate::actor::wrap_angle(dx.atan2(dz) - af).abs().to_degrees();
        let diff = crate::actor::wrap_angle(df - af).abs().to_degrees();
        dist <= self.dist && dy <= self.y_range.1 && -dy <= self.y_range.0 && to_def <= self.my_to_def && (self.ang.0..=self.ang.1).contains(&diff)
    }
}

fn atk_shape(gp: &GameParams, table: &str, id: i64) -> Option<(f32, [i16; 2])> {
    if !gp.has(table, id) {
        return None;
    }
    let radius = gp.float(table, id, "hit0_Radius").filter(|&r| r > 0.0).unwrap_or(0.3);
    let d = |k: &str| gp.int(table, id, k).unwrap_or(-1).clamp(-1, i16::MAX as i64) as i16;
    Some((radius, [d("hit0_DmyPoly1"), d("hit0_DmyPoly2")]))
}

fn behavior(gp: &GameParams, table: &str, base: i64, variation: i64, judge: i64) -> Option<i64> {
    // Variants share their base variation's behaviours (25001 -> 25000).
    [variation, variation - variation % 10, variation - variation % 100].into_iter().map(|v| base + v * 1000 + judge).find(|&id| gp.has(table, id))
}

/// The BehaviorParam row of an NPC's TAE judge id (its variation's, else its base's).
pub fn npc_behavior(gp: &GameParams, variation: i64, judge: i64) -> Option<i64> {
    behavior(gp, "BehaviorParam", 200_000_000, variation, judge)
}

/// NPC attack for a TAE judge id.
pub fn npc_attack(gp: &GameParams, variation: i64, judge: i64) -> Option<Attack> {
    behavior_attack(gp, behavior(gp, "BehaviorParam", 200_000_000, variation, judge)?)
}

/// The damage of AtkParam_Npc row `r` with no hit shape (a bullet's, which flies with its
/// own radius): all zero for a missing row.
pub fn npc_attack_values(gp: &GameParams, r: i64) -> Attack {
    attack_values(gp, "AtkParam_Npc", r)
}

/// [`npc_attack_values`] from either attack table ("AtkParam_Pc" for the hero's spells).
pub fn attack_values(gp: &GameParams, table: &str, r: i64) -> Attack {
    let f = |k: &str| gp.float(table, r, k).unwrap_or(0.0);
    let effects = crate::speffect::ids_of(gp, table, r, &ATK_EFFECTS);
    Attack { phys: f("atkPhys"), elem: [f("atkMag"), f("atkFire"), f("atkThun")], radius: 0.0, dummies: [-1, -1], stamina: 0.0, stam_dmg: f("atkStam"), poise_dmg: f("atkSuperArmor"), effects, obj: f("atkObj"), knockback: f("knockbackDist"), knock_time: knock_time(gp, table, r), sound: HitSound::of(gp, table, r, None) }
}

/// Attack of BehaviorParam row `b` (NPC swings; event damage objects such as the Asylum
/// boulder's behaviour 5110).
pub fn behavior_attack(gp: &GameParams, b: i64) -> Option<Attack> {
    if gp.int("BehaviorParam", b, "refType").unwrap_or(0) != 0 {
        return None; // bullet / special effect behaviours
    }
    let r = gp.int("BehaviorParam", b, "refId")?;
    let (radius, dummies) = atk_shape(gp, "AtkParam_Npc", r)?;
    let f = |k: &str| gp.float("AtkParam_Npc", r, k).unwrap_or(0.0);
    let effects = crate::speffect::ids_of(gp, "AtkParam_Npc", r, &ATK_EFFECTS);
    Some(Attack { phys: f("atkPhys"), elem: [f("atkMag"), f("atkFire"), f("atkThun")], radius, dummies, stamina: 0.0, stam_dmg: f("atkStam"), poise_dmg: f("atkSuperArmor"), effects, obj: f("atkObj"), knockback: f("knockbackDist"), knock_time: knock_time(gp, "AtkParam_Npc", r), sound: HitSound::of(gp, "AtkParam_Npc", r, None) })
}

/// The attack an SpEffect's `behaviorId` makes on its bearer: BehaviorParam row `b`'s AtkParam_Npc
/// (refType 0), shapeless (lava's 5090: 250 fire). None for other behaviours.
pub fn effect_attack(gp: &GameParams, b: i64) -> Option<Attack> {
    if gp.int("BehaviorParam", b, "refType")? != 0 {
        return None;
    }
    let r = gp.int("BehaviorParam", b, "refId")?;
    gp.has("AtkParam_Npc", r).then(|| attack_values(gp, "AtkParam_Npc", r))
}

/// Scaling fraction (0..1) of CalcCorrectGraph row `graph` at attribute value `stat`: the
/// stage containing `stat` interpolates between its growth values, shaped by the exponent
/// `adjPt_maxGrowVal` (positive: r^e, negative: 1 - (1 - r)^-e).
pub fn correct(gp: &GameParams, graph: i64, stat: i64) -> f32 {
    const T: &str = "CalcCorrectGraph";
    if !gp.has(T, graph) {
        return 0.0;
    }
    let f = |k: &str, i: usize| gp.float(T, graph, &format!("{k}{i}")).unwrap_or(0.0);
    let max: [f32; 5] = std::array::from_fn(|i| f("stageMaxVal", i));
    let grow: [f32; 5] = std::array::from_fn(|i| f("stageMaxGrowVal", i));
    let s = stat as f32;
    if s <= max[0] {
        return grow[0] / 100.0;
    }
    for i in 1..5 {
        if s <= max[i] {
            let span = max[i] - max[i - 1];
            let r = if span > 0.0 { (s - max[i - 1]) / span } else { 1.0 };
            let e = f("adjPt_maxGrowVal", i - 1);
            let r = if e > 0.0 {
                r.powf(e)
            } else if e < 0.0 {
                1.0 - (1.0 - r).powf(-e)
            } else {
                r
            };
            return (grow[i - 1] + (grow[i] - grow[i - 1]) * r) / 100.0;
        }
    }
    grow[4] / 100.0
}

/// Attribute indices of `progress::ATTR_NAMES` used for scaling.
const STR: usize = 3;
const DEX: usize = 4;
const INT: usize = 6;
const FAI: usize = 7;

/// A catalyst's, talisman's or pyromancy flame's Magic Adjust with the given attributes: 100
/// plus its `correctMagic` (by INT) and `correctFaith` (by Faith) through its CalcCorrectGraph
/// row (`correctType`). Spells deal their AtkParam_Pc damage times this / 100. Matches the
/// wiki's tables: the Sorcerer's Catalyst 109 at 10 INT, 142 at 20, 198 at 30, 240 at 99; the
/// Talisman 145 at 20 Faith, 200 at 99; the Ascended Pyromancy Flame 196. A flame's upgrades
/// are rows of their own, 100 apart (Pyromancy Flame 1330000 +0 .. 1331500 +15, Ascended
/// 1332000 .. 1332500), each with a larger `correctMagic` on a flat graph (15): 100, 105 at +1,
/// 125 at +5, 190 at +15, Ascended 196 .. 230.
pub fn magic_adjust(gp: &GameParams, weapon: i64, attrs: &[i64; 8]) -> f32 {
    const W: &str = "EquipParamWeapon";
    let Some(w) = gp.resolve(W, weapon) else { return 100.0 };
    let graph = gp.int(W, w, "correctType").unwrap_or(0);
    let f = |k: &str| gp.float(W, w, k).unwrap_or(0.0);
    100.0 + f("correctMagic") * correct(gp, graph, attrs[INT]) + f("correctFaith") * correct(gp, graph, attrs[FAI])
}

/// A weapon's attack rating with the given attributes: [physical, magic, fire, lightning],
/// plus the upgrade's stamina and poise damage rates. `weapon` may carry an upgrade level
/// (201005 = Longsword +5).
pub fn weapon_rating(gp: &GameParams, weapon: i64, attrs: &[i64; 8]) -> Option<([f32; 4], f32, f32)> {
    const W: &str = "EquipParamWeapon";
    const R: &str = "ReinforceParamWeapon";
    let w = gp.resolve(W, weapon)?;
    let level = weapon - w;
    let rid = gp.int(W, w, "reinforceTypeId").filter(|&t| t >= 0).map(|t| t + level);
    let rate = |k: &str| rid.filter(|&r| gp.has(R, r)).and_then(|r| gp.float(R, r, k)).unwrap_or(1.0);
    let wf = |k: &str| gp.float(W, w, k).unwrap_or(0.0);
    let graph = gp.int(W, w, "correctType").unwrap_or(0);
    let scale = |field: &str, rate_field: &str, attr: usize| wf(field) * rate(rate_field) / 100.0 * correct(gp, graph, attrs[attr]);
    let phys = wf("attackBasePhysics") * rate("physicsAtkRate") * (1.0 + scale("correctStrength", "correctStrengthRate", STR) + scale("correctAgility", "correctAgilityRate", DEX));
    let mag = wf("attackBaseMagic") * rate("magicAtkRate") * (1.0 + scale("correctMagic", "correctMagicRate", INT) + scale("correctFaith", "correctFaithRate", FAI));
    let fire = wf("attackBaseFire") * rate("fireAtkRate");
    let thun = wf("attackBaseThunder") * rate("thunderAtkRate");
    Some(([phys, mag, fire, thun], rate("staminaAtkRate"), rate("saWeaponAtkRate")))
}

/// Total damage of a hit after each damage type's defence.
pub fn hit_damage(atk: &Attack, def_phys: f32, def_elem: [f32; 3]) -> f32 {
    let d = damage(atk.phys, def_phys) + (0..3).map(|k| damage(atk.elem[k], def_elem[k])).sum::<f32>();
    if atk.phys <= 0.0 && atk.elem.iter().all(|&e| e <= 0.0) { 0.0 } else { d.max(1.0) }
}

/// Player weapon attack for a TAE judge id, with the hero's attributes for scaling.
pub fn pc_attack(gp: &GameParams, weapon: i64, judge: i64, attrs: &[i64; 8]) -> Option<Attack> {
    let w = gp.resolve("EquipParamWeapon", weapon)?;
    let variation = gp.int("EquipParamWeapon", w, "behaviorVariationId")?;
    pc_behavior_attack(gp, weapon, behavior(gp, "BehaviorParam_PC", 100_000_000, variation, judge)?, attrs)
}

/// Player attack of BehaviorParam_PC row `b` itself (TAE 307 strikes such as the kick's 410),
/// rated with the weapon in hand.
pub fn pc_behavior_attack(gp: &GameParams, weapon: i64, b: i64, attrs: &[i64; 8]) -> Option<Attack> {
    let w = gp.resolve("EquipParamWeapon", weapon)?;
    if gp.int("BehaviorParam_PC", b, "refType").unwrap_or(0) != 0 {
        return None;
    }
    let r = gp.int("BehaviorParam_PC", b, "refId")?;
    let (radius, dummies) = atk_shape(gp, "AtkParam_Pc", r)?;
    let a = |k: &str| gp.float("AtkParam_Pc", r, k).unwrap_or(0.0);
    if a("hit0_Radius") <= 0.0 && gp.int("AtkParam_Pc", r, "hit0_DmyPoly1").unwrap_or(-1) < 0 {
        // No hitbox of its own: a bodily strike (the kick, AtkParam_Pc 210), not the blade.
        // Its flat values apply (0 damage, poise 45, guard attack x99), not the weapon rating.
        return Some(Attack {
            phys: a("atkPhys"),
            elem: [a("atkMag"), a("atkFire"), a("atkThun")],
            radius,
            dummies,
            stamina: gp.float("BehaviorParam_PC", b, "stamina").unwrap_or(0.0),
            stam_dmg: a("atkStam"),
            poise_dmg: a("atkSuperArmor"),
            obj: a("atkObj"),
            effects: crate::speffect::ids_of(gp, "AtkParam_Pc", r, &ATK_EFFECTS),
            knockback: a("knockbackDist"),
            knock_time: knock_time(gp, "AtkParam_Pc", r),
            sound: HitSound::of(gp, "AtkParam_Pc", r, Some(weapon)),
        });
    }
    let (ar, stam_rate, sa_rate) = weapon_rating(gp, weapon, attrs)?;
    let wf = |k: &str| gp.float("EquipParamWeapon", w, k).unwrap_or(0.0);
    let corr = |k: &str| gp.float("AtkParam_Pc", r, k).unwrap_or(100.0) / 100.0;
    // Player attacks scale the weapon's rating and base stamina/poise damage by the AtkParam
    // corrections (motion values).
    Some(Attack {
        phys: ar[0] * corr("atkPhysCorrection"),
        elem: [ar[1] * corr("atkMagCorrection"), ar[2] * corr("atkFireCorrection"), ar[3] * corr("atkThunCorrection")],
        radius,
        dummies,
        stamina: gp.float("BehaviorParam_PC", b, "stamina").unwrap_or(0.0),
        stam_dmg: a("atkStam") + wf("attackBaseStamina") * stam_rate * a("atkStamCorrection") / 100.0,
        poise_dmg: a("atkSuperArmor") + wf("saWeaponDamage") * sa_rate * a("atkSuperArmorCorrection") / 100.0,
        obj: a("atkObj"),
        effects: [crate::speffect::ids_of(gp, "AtkParam_Pc", r, &ATK_EFFECTS), crate::speffect::ids_of(gp, "EquipParamWeapon", w, &WEAPON_EFFECTS)].concat(),
        knockback: a("knockbackDist"),
        knock_time: knock_time(gp, "AtkParam_Pc", r),
        sound: HitSound::of(gp, "AtkParam_Pc", r, Some(weapon)),
    })
}

/// The arrow or bolt `ammo` fired by `weapon` (a bow or crossbow) at TAE judge `judge` (300;
/// 400 from the left hand): BehaviorParam_PC [100000000 + the ammo's `behaviorVariationId` x
/// 1000 + judge] (refType 1: Standard Arrow 1000 -> 101000300 -> BulletParam 500; bolts
/// 1100.. -> 600..), whose AtkParam_Pc (2000.., `isArrowAtk`) has no damage of its own: the
/// bow's attack rating plus the arrow's, times its corrections. Its stamina is the row's.
pub fn shot(gp: &GameParams, weapon: i64, ammo: i64, judge: i64, attrs: &[i64; 8]) -> Option<crate::bullet::Def> {
    const B: &str = "BehaviorParam_PC";
    let a = gp.resolve("EquipParamWeapon", ammo)?;
    let variation = gp.int("EquipParamWeapon", a, "behaviorVariationId")?;
    let b = behavior(gp, B, 100_000_000, variation, judge)?;
    if gp.int(B, b, "refType")? != 1 {
        return None;
    }
    let mut def = crate::bullet::by_id(gp, gp.int(B, b, "refId")?, true, 1.0)?;
    let (bow, ..) = weapon_rating(gp, weapon, attrs)?;
    let (arrow, ..) = weapon_rating(gp, a, attrs)?;
    let r = gp.int("Bullet", def.id, "atkId_Bullet").unwrap_or(-1);
    let corr = |k: &str| gp.float("AtkParam_Pc", r, k).unwrap_or(100.0) / 100.0;
    def.attack.phys += (bow[0] + arrow[0]) * corr("atkPhysCorrection");
    for (k, c) in ["atkMagCorrection", "atkFireCorrection", "atkThunCorrection"].into_iter().enumerate() {
        def.attack.elem[k] += (bow[k + 1] + arrow[k + 1]) * corr(c);
    }
    def.attack.stamina = gp.float(B, b, "stamina").unwrap_or(0.0);
    def.attack.sound = HitSound::of(gp, "AtkParam_Pc", r, Some(weapon));
    def.look = [def.attack.phys, def.attack.elem[0], def.attack.elem[1], def.attack.elem[2]];
    Some(def)
}

/// Attributes as a two-handed swing counts them: DS1 takes Strength x1.5 when two-handing
/// (wikidot controls: "Gives you a 1.5x strength increase").
pub fn two_handed_attrs(attrs: &[i64; 8]) -> [i64; 8] {
    let mut a = *attrs;
    a[STR] = a[STR] * 3 / 2;
    a
}

/// How much of a defence point an attack loses (see [`damage`]).
pub const DEF_FACTOR: f32 = 0.32;

/// Damage after defence: the attack less about a third of the defence, never below 10% of
/// it, and never above 75% of it until wikidot's high branch passes that (0.9 at 8x the
/// defence). Fitted to a recording of the original (part 1, 9:39-10:47): a Hand Axe R1
/// (AR 86.8) does 62 to the Asylum Demon (def 83), 37-38 to hollows of def 77 x 2.06 (area
/// SpEffect 7007) and 18 to soldiers of def 103 x 2.06; this gives 60, 36 and 19. The demon's
/// swings (190-210) hit the Pyromancer (def 73) for about 152 and 155; this gives 142-158.
/// (wikidot's whole curve gives 36, 15 and 9 for the R1s; a plain atk^2/(atk+def) 44, 31, 25.)
pub fn damage(atk: f32, def: f32) -> f32 {
    if atk <= 0.0 {
        return 0.0;
    }
    let r = atk / def.max(1e-3);
    let high = if r >= 8.0 { 0.9 } else { 0.9 - 0.8 / 121.0 * (r - 8.0) * (r - 8.0) };
    let ratio = (1.0 - DEF_FACTOR / r).min(high.max(0.75)).max(0.1);
    (atk * ratio).max(1.0)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Squared distance between segments p1-q1 and p2-q2.
pub fn segment_dist2(p1: [f32; 3], q1: [f32; 3], p2: [f32; 3], q2: [f32; 3]) -> f32 {
    let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (s, t) = if a <= 1e-9 && e <= 1e-9 {
        (0.0, 0.0)
    } else if a <= 1e-9 {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = dot(d1, r);
        if e <= 1e-9 {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = dot(d1, d2);
            let den = a * e - b * b;
            let mut s = if den > 1e-9 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    let c1 = [p1[0] + d1[0] * s, p1[1] + d1[1] * s, p1[2] + d1[2] * s];
    let c2 = [p2[0] + d2[0] * t, p2[1] + d2[1] * t, p2[2] + d2[2] * t];
    let d = sub(c1, c2);
    dot(d, d)
}

/// Does a swept hit sphere (segment a-b, radius r) touch a tail: the chain of its bones' world
/// positions (root first), `radius` thick? The two links at the root are the body's (a cut
/// tail model starts past them: the gargoyle's c5352 is Tail3.., the drake's c3431 too).
pub fn hits_tail(a: [f32; 3], b: [f32; 3], r: f32, chain: &[[f32; 3]], radius: f32) -> bool {
    let skip = if chain.len() > 4 { 2 } else { 0 };
    chain[skip.min(chain.len())..].windows(2).any(|w| segment_dist2(a, b, w[0], w[1]) <= (r + radius).powi(2))
}

/// Does a swept hit sphere (segment a-b, radius r) touch an upright capsule standing at `base`?
pub fn hits_capsule(a: [f32; 3], b: [f32; 3], r: f32, base: [f32; 3], radius: f32, height: f32) -> bool {
    let top = [base[0], base[1] + height, base[2]];
    segment_dist2(a, b, base, top) <= (r + radius).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameparam::tests::table;

    #[test]
    fn a_swing_hits_the_tail_past_its_root() {
        let chain: Vec<[f32; 3]> = (0..8).map(|k| [0.0, 1.0, -(k as f32) * 0.5]).collect();
        // Across the tail's tip, 3 m behind.
        assert!(hits_tail([-1.0, 1.0, -3.0], [1.0, 1.0, -3.0], 0.2, &chain, 0.3));
        // Above it, out of reach.
        assert!(!hits_tail([-1.0, 2.0, -3.0], [1.0, 2.0, -3.0], 0.2, &chain, 0.3));
        // At the root (the body's links): not the tail.
        assert!(!hits_tail([-1.0, 1.0, -0.2], [1.0, 1.0, -0.2], 0.2, &chain, 0.3));
        assert!(!hits_tail([0.0; 3], [1.0; 3], 0.2, &[], 0.3));
    }

    fn params() -> GameParams {
        let mut gp = GameParams::default();
        table(
            &mut gp,
            "NpcParam",
            &["hp", "def_phys", "hitRadius", "hitHeight", "turnVellocity", "behaviorVariationId", "animIdOffset", "teamType", "getSoul"],
            &[(250000, &[53.0, 77.0, 0.4, 1.5, 180.0, 25000.0, 0.0, 0.0, 20.0]), (6000, &[0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 2.0, 1000.0]), (223000, &[2100.0, 100.0, 1.5, 4.0, 90.0, 223000.0, 0.0, 1.0, 0.0])],
        );
        table(&mut gp, "CharaInitParam", &["baseVit"], &[(6000, &[16.0])]);
        table(&mut gp, "BehaviorParam", &["refType", "refId"], &[(225000100, &[0.0, 250000.0]), (225000110, &[1.0, 5.0])]);
        table(&mut gp, "AtkParam_Npc", &["atkPhys", "hit0_Radius", "hit0_DmyPoly1", "hit0_DmyPoly2", "spEffectId0", "spEffectId1"], &[(250000, &[100.0, 0.4, 1.0, 11.0, 5250.0, 0.0])]);
        table(&mut gp, "EquipParamWeapon", &["behaviorVariationId", "attackBasePhysics", "spEffectBehaviorId0", "spEffectBehaviorId1"], &[(201000, &[2300.0, 80.0, 6400.0, -1.0])]);
        table(&mut gp, "BehaviorParam_PC", &["refType", "refId", "stamina"], &[(102300010, &[0.0, 2300010.0, 20.0])]);
        table(&mut gp, "AtkParam_Pc", &["atkPhysCorrection", "hit0_Radius", "hit0_DmyPoly1", "hit0_DmyPoly2"], &[(2300010, &[110.0, 0.4, 100.0, 110.0])]);
        gp
    }

    #[test]
    fn npc_stats_from_params() {
        let mut gp = GameParams::default();
        table(&mut gp, "NpcParam", &["hp", "resist_poison", "resist_desease", "resist_blood", "resist_curse"], &[(250000, &[53.0, 66.0, 66.0, 999.0, 0.0])]);
        assert_eq!(npc_stats(&gp, 250000, -1, -1).resist, [66.0, 66.0, 999.0, 0.0]);
        let gp = params();
        let s = npc_stats(&gp, 250001, -1, -1);
        assert_eq!((s.max_hp, s.def_phys, s.variation, s.souls), (53.0, 77.0, 25000, 20));
        assert!((s.turn_rate - std::f32::consts::PI).abs() < 1e-5 && s.hostile);
        // Human NPC: no hp in NpcParam -> from Vitality; team 2 / talk id -> friendly.
        let h = npc_stats(&gp, 6000, 101600, 6000);
        assert_eq!(h.max_hp, hp_from_vit(16));
        assert!(!h.hostile);
        assert_eq!(npc_stats(&gp, 1, -1, -1), Stats::default());
        // Asylum Demon: team 1 is a boss, and hostile.
        let b = npc_stats(&gp, 223000, -1, -1);
        assert!(b.hostile && b.boss && !s.boss);
    }

    #[test]
    fn attack_chain_resolves() {
        let gp = params();
        let a = npc_attack(&gp, 25000, 100).unwrap();
        assert_eq!((a.phys, a.radius, a.dummies), (100.0, 0.4, [1, 11]));
        assert_eq!(a.effects, [5250], "poison on hit");
        assert_eq!(npc_attack(&gp, 25001, 100).map(|a| a.phys), Some(100.0));
        assert!(npc_attack(&gp, 25000, 110).is_none(), "bullet behaviour");
        assert!(npc_attack(&gp, 25000, 999).is_none());
        let p = pc_attack(&gp, 201000, 10, &[10; 8]).unwrap();
        assert!((p.phys - 88.0).abs() < 1e-4);
        assert_eq!((p.dummies, p.stamina), ([100, 110], 20.0));
        assert_eq!(p.effects, [6400], "the weapon's bleed");
        assert_eq!(pc_attack(&gp, 201003, 10, &[10; 8]).map(|a| a.dummies), Some([100, 110]));
    }

    #[test]
    fn think_param_senses() {
        let mut gp = params();
        table(&mut gp, "NpcThinkParam", &["eye_dist", "eye_angY", "ear_dist", "maxBackhomeDist", "BattleStartDist"], &[(225000, &[40.0, 120.0, 10.0, 9999.0, 20.0]), (225001, &[8.0, 90.0, 3.0, 25.0, 9.0])]);
        let mut s = Stats::default();
        apply_think(&gp, 225000, &mut s);
        assert_eq!((s.eye_dist, s.ear_dist, s.leash, s.battle_start), (40.0, 10.0, f32::INFINITY, 20.0));
        assert!((s.eye_ang - 120f32.to_radians()).abs() < 1e-5);
        apply_think(&gp, 225001, &mut s);
        assert_eq!((s.eye_dist, s.ear_dist, s.leash, s.battle_start), (8.0, 3.0, 25.0, 9.0));
        let mut d = Stats::default();
        apply_think(&gp, -1, &mut d);
        assert_eq!(d, Stats::default());
    }

    #[test]
    fn damage_scales_with_defence() {
        assert_eq!(damage(0.0, 50.0), 0.0);
        assert!((damage(80.0, 77.0) - 55.36).abs() < 0.1);
        assert!((damage(100.0, 0.0) - 90.0).abs() < 1e-3);
        assert!(damage(10.0, 10000.0) >= 1.0);
        assert!(damage(100.0, 50.0) > damage(100.0, 150.0));
    }

    #[test]
    fn guard_absorbs_by_cut_and_stability() {
        let g = Guard { cut: 100.0, elem_cut: [30.0, 70.0, 50.0], stability: 55.0, parry: true, material: FLESH_MATERIAL };
        let a = Attack { stam_dmg: 20.0, ..Attack::new(100.0, 0.3, [-1, -1]) };
        let (hp, st) = guarded(&a, 0.0, [0.0; 3], &g);
        assert_eq!(hp, 0.0);
        assert!((st - 9.0).abs() < 1e-4, "{st}");
        // Weak shield: damage leaks through; stamina floor is 20% of the hit.
        let (hp, st) = guarded(&Attack::new(100.0, 0.3, [-1, -1]), 0.0, [0.0; 3], &Guard { cut: 60.0, elem_cut: [0.0; 3], stability: 0.0, parry: false, material: FLESH_MATERIAL });
        let open = damage(100.0, 0.0);
        assert!((hp - open * 0.4).abs() < 1e-3 && (st - 20.0).abs() < 1e-4, "{hp} {st}");
        // Fire leaks through a 100% physical shield by its 70% fire cut.
        let fire = Attack { elem: [0.0, 100.0, 0.0], ..Attack::new(0.0, 0.3, [-1, -1]) };
        let (hp, _) = guarded(&fire, 0.0, [0.0; 3], &g);
        assert!((hp - open * 0.3).abs() < 1e-3, "{hp}");
    }

    /// CalcCorrectGraph row 0 of PTDE: stages 1/10/20/40/99 -> 0/5/40/85/100 %, linear.
    fn graph(gp: &mut GameParams) {
        let mut fields = Vec::new();
        let mut vals = Vec::new();
        for (i, (m, g)) in [(1.0, 0.0), (10.0, 5.0), (20.0, 40.0), (40.0, 85.0), (99.0, 100.0)].into_iter().enumerate() {
            fields.push(format!("stageMaxVal{i}"));
            vals.push(m);
            fields.push(format!("stageMaxGrowVal{i}"));
            vals.push(g);
            fields.push(format!("adjPt_maxGrowVal{i}"));
            vals.push(1.0);
        }
        let names: Vec<&str> = fields.iter().map(String::as_str).collect();
        table(gp, "CalcCorrectGraph", &names, &[(0, &vals)]);
    }

    #[test]
    fn correct_graph_interpolates_stages() {
        let mut gp = GameParams::default();
        graph(&mut gp);
        assert_eq!(correct(&gp, 0, 1), 0.0);
        assert!((correct(&gp, 13, 0) - 0.0).abs() < 1e-6, "row 13 missing");
        assert!((correct(&gp, 0, 15) - 0.225).abs() < 1e-5, "{}", correct(&gp, 0, 15));
        assert!((correct(&gp, 0, 40) - 0.85).abs() < 1e-5);
        assert_eq!(correct(&gp, 0, 99), 1.0);
        assert_eq!(correct(&gp, 0, 150), 1.0);
        assert!(correct(&gp, 0, 30) > correct(&gp, 0, 20), "monotonic");
    }

    #[test]
    fn weapon_rating_scales_with_attributes_and_upgrades() {
        let mut gp = GameParams::default();
        graph(&mut gp);
        table(
            &mut gp,
            "EquipParamWeapon",
            &["attackBasePhysics", "attackBaseMagic", "attackBaseFire", "correctStrength", "correctAgility", "correctMagic", "reinforceTypeId", "correctType"],
            &[(201000, &[80.0, 0.0, 0.0, 51.0, 51.0, 0.0, 0.0, 0.0]), (1300000, &[50.0, 60.0, 10.0, 0.0, 0.0, 100.0, -1.0, 0.0])],
        );
        table(&mut gp, "ReinforceParamWeapon", &["physicsAtkRate", "correctStrengthRate", "correctAgilityRate"], &[(0, &[1.0, 1.0, 1.0]), (5, &[1.5, 1.05, 1.05])]);
        let mut attrs = [10; 8];
        attrs[3] = 15;
        attrs[4] = 15;
        let (ar, ..) = weapon_rating(&gp, 201000, &attrs).unwrap();
        // 80 x (1 + 2 x 0.51 x 0.225).
        assert!((ar[0] - 80.0 * (1.0 + 2.0 * 0.51 * 0.225)).abs() < 1e-3, "{ar:?}");
        let (up, ..) = weapon_rating(&gp, 201005, &attrs).unwrap();
        assert!((up[0] - 120.0 * (1.0 + 2.0 * 0.51 * 1.05 * 0.225)).abs() < 1e-3, "+5: {up:?}");
        attrs[3] = 40;
        assert!(weapon_rating(&gp, 201000, &attrs).unwrap().0[0] > ar[0], "more strength, more damage");
        // Magic weapon scaling with Intelligence; no reinforce row -> rate 1.
        attrs[6] = 40;
        let (m, ..) = weapon_rating(&gp, 1300000, &attrs).unwrap();
        assert!((m[1] - 60.0 * 1.85).abs() < 1e-3 && m[2] == 10.0 && m[0] == 50.0, "{m:?}");
        assert!(weapon_rating(&gp, 999, &attrs).is_none());
    }

    #[test]
    fn damage_matches_the_original_hand_axe_numbers() {
        // Part 1 of the reference recording: R1 with AR 86.8 against three defences.
        for (def, seen) in [(83.0, 62.0), (77.0 * 2.06, 37.5), (103.0 * 2.06, 18.0)] {
            assert!((damage(86.8, def) - seen).abs() < 2.0, "def {def}: {} vs {seen}", damage(86.8, def));
        }
        assert_eq!(damage(100.0, 5000.0), 10.0, "at least a tenth");
        // The demon's swings on the Pyromancer (def 73): about 152 and 155 in the video.
        for atk in [190.0, 205.0, 210.0] {
            assert!((140.0..160.0).contains(&damage(atk, 73.0)), "{atk}: {}", damage(atk, 73.0));
        }
        assert!((damage(500.0, 50.0) / 500.0 - 0.9).abs() < 0.01, "wikidot's top: 90%");
    }

    #[test]
    fn hit_damage_sums_damage_types_against_their_defences() {
        let a = Attack { elem: [0.0, 50.0, 0.0], ..Attack::new(100.0, 0.3, [-1, -1]) };
        let d = hit_damage(&a, 50.0, [10.0, 200.0, 10.0]);
        assert!((d - (damage(100.0, 50.0) + damage(50.0, 200.0))).abs() < 1e-4);
        assert_eq!(hit_damage(&Attack::new(0.0, 0.3, [-1, -1]), 50.0, [50.0; 3]), 0.0);
        assert!(hit_damage(&Attack::new(1.0, 0.3, [-1, -1]), 9999.0, [50.0; 3]) >= 1.0);
    }

    #[test]
    fn throw_reach_checks_distance_and_angles() {
        let t = Throw { riposte: false, dist: 1.5, ang: (0.0, 60.0), my_to_def: 60.0, y_range: (1.0, 1.0), atk_anim: 3400, def_anim: 2500 };
        // Behind the victim, both facing +Z.
        assert!(t.reachable([0.0; 3], 0.0, [0.0, 0.0, 1.0], 0.0));
        assert!(!t.reachable([0.0; 3], 0.0, [0.0, 0.0, 2.0], 0.0), "too far");
        assert!(!t.reachable([0.0; 3], 0.0, [0.0, 0.0, 1.0], std::f32::consts::PI), "victim faces us");
        assert!(!t.reachable([0.0; 3], std::f32::consts::PI, [0.0, 0.0, 1.0], std::f32::consts::PI), "victim behind us");
        assert!(!t.reachable([0.0; 3], 0.0, [0.0, 2.0, 1.0], 0.0), "height");
    }

    #[test]
    fn capsule_hits() {
        let base = [0.0, 0.0, 0.0];
        assert!(hits_capsule([0.6, 1.0, 0.0], [1.5, 1.0, 0.0], 0.3, base, 0.4, 1.5));
        assert!(!hits_capsule([1.2, 1.0, 0.0], [2.0, 1.0, 0.0], 0.3, base, 0.4, 1.5));
        assert!(!hits_capsule([0.0, 2.5, 0.0], [0.0, 3.0, 0.0], 0.3, base, 0.4, 1.5), "above the head");
        assert!(hits_capsule([-1.0, 1.0, 0.5], [1.0, 1.0, 0.5], 0.2, base, 0.4, 1.5), "swept through");
        assert!((segment_dist2([0.0; 3], [0.0; 3], [3.0, 4.0, 0.0], [3.0, 4.0, 0.0]) - 25.0).abs() < 1e-4);
    }
}
