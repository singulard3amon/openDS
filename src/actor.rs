//! Third-person character controller and NPC behaviour. No GL/SDL dependencies.
//!
//! The hero uses locomotion loops (speeds measured from the clips' root motion, playback
//! rate following the actual speed) and root motion for one-shot actions (rolls, backsteps,
//! attacks, hits, landings), which TAE JumpTable windows may cut short. TAE attack
//! windows (event type 1) expose the behaviour judge id that `game::World` resolves to
//! GameParam attacks. NPCs run a small melee AI (idle -> chase -> attack -> return home)
//! with NpcThinkParam senses.
use crate::anim::{self, Clip};
use crate::character::Character;
use crate::collide::Collider;
use crate::combat::Stats;
use crate::flver::{self, Affine};
use crate::hkx::Qs;
use crate::player::Player as Body;

const TURN_RATE: f32 = 10.0;
const FALLBACK_SPEED: [f32; 3] = [1.5, 3.7, 6.0];
/// DS1 character models face -Z in model space.
const MODEL_YAW_OFFSET: f32 = std::f32::consts::PI;

pub const STAMINA_REGEN: f32 = 45.0;
pub const SPRINT_DRAIN: f32 = 12.0;
pub const ROLL_COST: f32 = 20.0;
pub const ATTACK_COST: f32 = 20.0;
pub const JUMP_COST: f32 = 20.0;
/// Invulnerability windows (clip seconds) of the roll and backstep.
const ROLL_IFRAMES: (f32, f32) = (0.1, 0.55);
const BACKSTEP_IFRAMES: (f32, f32) = (0.05, 0.3);

/// Per-frame controls. `mv` is camera-relative: x = right, y = forward.
#[derive(Debug, Clone, Copy, Default)]
pub struct Controls {
    pub mv: [f32; 2],
    pub cam_yaw: f32,
    pub sprint: bool,
    pub walk: bool,
    /// Edge-triggered buttons (pressed this frame). Roll while sprinting jumps.
    pub roll: bool,
    /// Light attack (R1).
    pub attack: bool,
    /// Heavy attack (R2).
    pub heavy: bool,
    /// Edge-triggered interact (grab ladders).
    pub interact: bool,
    /// Edge-triggered: drink an Estus Flask.
    pub use_item: bool,
    /// Held: raise the shield (L1).
    pub guard: bool,
    /// Edge-triggered: parry (L2).
    pub parry: bool,
    /// Edge-triggered: toggle lock-on (handled by `game::World`).
    pub lock: bool,
    /// Edge-triggered: two-hand the right weapon or go back to one hand (Y).
    pub two_hand: bool,
}

/// Estus Flask: limited charges, refilled on respawn. The heal comes from
/// params (+0 flask: 300 HP) and lands when the drink finishes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estus {
    pub charges: u32,
    pub max: u32,
    /// HP restored per drink (from params when loaded, see `GameParams::estus_heal`).
    pub heal: f32,
    /// Seconds left in the current drink (0 = not drinking). Timer drinks only: characters
    /// without the drink clips.
    pub drinking: f32,
    /// Clip drinks: the charge is spent and the heal waits for the drink clip's TAE event; a
    /// hit before it loses the heal.
    pub pending: bool,
}

pub const ESTUS_MAX: u32 = 5;
pub const ESTUS_HEAL: f32 = 300.0;
pub const ESTUS_TIME: f32 = 1.2;
/// The Estus drink: raise the flask, drink (TAE event [`ITEM_EFFECT_EVENT`] heals), lower it.
pub const DRINK_CLIPS: [u32; 3] = [7585, 7586, 7587];

/// Item clips by EquipParamGoods `goodsUseAnim` (the game picks them in code, not a linear
/// mapping): 2 the Throwing Knife's quick overhand throw a00_7540 and 3 the Firebomb's
/// deeper lob a00_7550 (the only clips with the "swing-hand" sound c000005300; told apart by
/// their poses), 6 the Homeward Bone and Darksign's a00_7560 ("pocket" sound, then FFX 22741
/// held a second before its TAE 65: not yet checked against a recording).
pub const USE_CLIPS: [(i64, u32); 3] = [(2, 7540), (3, 7550), (6, 7560)];
/// Resting at a bonfire: sit down onto the ground, sit (knees up, arms on them), stand up
/// (a00_7802, 7800, 7801: the pelvis goes 0.93 -> 0.20 m and back; the reference walkthrough, part 1,
/// 12:48: the hero sits by the bonfire while its menu is open).
pub const REST_CLIPS: [u32; 3] = [7802, 7800, 7801];

/// DS1's gestures in Gesture Menu order: the name (menu FMG 70, ids 127000..) and its clip
/// (a00_6800..6810, 6815, 6820, 6825, 6830 in c0000_a00_md). The game data doesn't link the
/// two, so the clips were matched by eye from screenshots: Beckon, Point forward, Hurrah!,
/// Bow, Shrug, Wave, Praise the Sun and Point up are clear; the other seven are best guesses
/// (to be checked in play).
/// Every animation a DS1 map script forces on the player (ForceAnimationPlayback 10000, all
/// maps; the fog walk 7410 has its own handling): the mimic's bite 7521, lever pulls, ...
/// Also every ObjAct's own move (ObjActParam playerAnimId): chests 7521, doors 7110/7120,
/// levers 8000/8022/8023, 7150/7152.
pub const EVENT_CLIPS: [u32; 26] = [6950, 7110, 7111, 7112, 7114, 7120, 7150, 7152, 7521, 7697, 7701, 7815, 7817, 7895, 7896, 7897, 7910, 7911, 7912, 8000, 8005, 8010, 8020, 8021, 8022, 8023];

pub const GESTURE_CLIPS: [(&str, u32); 15] = [
    ("Beckon", 6805),
    ("Point forward", 6815),
    ("Hurrah!", 6820),
    ("Bow", 6803),
    ("Joy", 6825),
    ("Shrug", 6806),
    ("Wave", 6804),
    ("Praise the Sun", 6801),
    ("Point up", 6802),
    ("Point down", 6800),
    ("Look skyward", 6810),
    ("Well! What is it!", 6830),
    ("Prostration", 6807),
    ("Proper bow", 6808),
    ("Prayer", 6809),
];
/// TAE event type that applies a used item's effect (in every a00_75xx use clip).
pub const ITEM_EFFECT_EVENT: u32 = 65;
/// TAE event of a cast clip: the attuned spell leaves the hand (args: the hand's dummy).
pub const CAST_EVENT: u32 = 64;
/// The cast clips: a00_6500 + MagicParam `refType` with the right hand, a00_6400 + it with
/// the left (Soul Arrow 0, Heal 3, Fireball 5, Lightning Spear 19, Heavy Soul Arrow 22).
pub const CAST_CLIPS: [u32; 2] = [6500, 6400];
/// TAE event type that puts a weapon away or back: args (3100 = right hand, 6 hide / 5 show).
pub const WEAPON_SHOW_EVENT: u32 = 112;

impl Default for Estus {
    fn default() -> Estus {
        Estus { charges: ESTUS_MAX, max: ESTUS_MAX, heal: ESTUS_HEAL, drinking: 0.0, pending: false }
    }
}

impl Estus {
    /// Starts a drink; false if empty or already drinking.
    pub fn drink(&mut self) -> bool {
        if self.charges == 0 || self.drinking > 0.0 {
            return false;
        }
        self.charges -= 1;
        self.drinking = ESTUS_TIME;
        true
    }

    /// Advances the drink; returns the HP to restore when it completes this frame.
    pub fn update(&mut self, dt: f32) -> f32 {
        if self.drinking <= 0.0 {
            return 0.0;
        }
        self.drinking -= dt;
        if self.drinking <= 0.0 {
            self.drinking = 0.0;
            self.heal
        } else {
            0.0
        }
    }

    pub fn refill(&mut self) {
        self.charges = self.max;
        self.drinking = 0.0;
        self.pending = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Idle,
    Walk,
    Run,
    Sprint,
    Roll,
    Backstep,
    Attack(u8),
    Fall,
    /// Landing after a fall (a00_7031 / heavy a00_7033).
    Land,
    Climb,
    Jump,
    Hit,
    Death,
    /// Blocked a hit with the shield up (a{shield}_5150).
    GuardHit,
    /// Guard broken by running out of stamina (a{shield}_5200).
    GuardBreak,
    Parry,
    /// Backstab / riposte (ThrowParam attack clip).
    Throw,
    /// Drinking Estus: stage 0 raises the flask, 1 drinks (heals), 2 lowers it.
    Drink(u8),
    /// Casting the attuned spell ([`CAST_CLIPS`]).
    Cast,
    /// A gesture from the Start menu ([`GESTURE_CLIPS`]).
    Gesture,
    /// Using an item with its own clip ([`USE_CLIPS`]): a throw, the Homeward Bone.
    Item,
    /// At a bonfire ([`REST_CLIPS`]): 0 sitting down, 1 seated, 2 standing up.
    Rest(u8),
    /// A clip a map script forces ([`EVENT_CLIPS`]): no control until it ends.
    Event,
    /// Plunging attack (attack while falling, as onto the Asylum Demon): 0 the start (3800),
    /// 1 the fall with the blade down (3801, looped, its hit windows live), 2 the impact on
    /// landing (3810: a hit at once, then the recovery).
    Plunge(u8),
}

impl Action {
    fn one_shot(self) -> bool {
        matches!(self, Action::Roll | Action::Backstep | Action::Attack(_) | Action::Jump | Action::Hit | Action::Death | Action::Land | Action::GuardHit | Action::GuardBreak | Action::Parry | Action::Throw | Action::Drink(_) | Action::Gesture | Action::Item | Action::Rest(_) | Action::Event | Action::Plunge(_) | Action::Cast)
    }

    /// One-shots that TAE JumpTable windows may cut short.
    fn cancellable(self) -> bool {
        matches!(self, Action::Roll | Action::Backstep | Action::Attack(_) | Action::Hit | Action::Land | Action::GuardHit | Action::Gesture | Action::Item | Action::Cast)
    }
}

/// The player's ladder clips (c0000 a00_70xx, measured from their root motion and hand bones).
/// Pairs are indexed by hand phase: 0 = left hand high, 1 = right hand high. Every rung clip
/// starts in one phase and ends in the other, so picking by phase keeps the hands continuous
/// in either direction.
#[derive(Debug, Clone, Default)]
pub struct LadderClips {
    /// 7010: from the floor onto the ladder (0.83 s, +0.47 m), ends phase 0.
    pub mount_bottom: Option<usize>,
    /// 7020: from the landing, turning round onto the ladder (2 s, -1.54 m), ends phase 0.
    pub mount_top: Option<usize>,
    /// 7011 / 7012: one rung up (0.4 s, +0.5 m) from phase 0 / 1.
    pub up: [Option<usize>; 2],
    /// 7021 / 7022: one rung down (0.4 s, -0.5 m) from phase 0 / 1.
    pub down: [Option<usize>; 2],
    /// 7013 / 7014: off the top onto the landing (1.67 s, +1.54 m, 0.94 m forward).
    pub exit_top: [Option<usize>; 2],
    /// 7023 / 7024: off the bottom onto the floor (1.07 s, -0.46 m).
    pub exit_bottom: [Option<usize>; 2],
    /// 7030 / 7040: holding on.
    pub hold: [Option<usize>; 2],
    /// 7000 / 7001 / 7002: sliding down (roll / B on the ladder): start, the loop (0.5 m per
    /// 0.1 s), and the landing at the foot (-0.46 m, ends standing).
    pub slide: [Option<usize>; 3],
}

/// One ladder move: the hero goes from `from` to `to` following the clip's root motion (its
/// vertical curve, and the horizontal one for steps on and off the top), or linearly in
/// `dur` seconds without the clip.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LadderMove {
    kind: LadderKind,
    clip: Option<usize>,
    from: [f32; 3],
    to: [f32; 3],
    facing: f32,
    t: f32,
    dur: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LadderKind {
    Mount,
    Rung,
    ExitTop,
    ExitBottom,
    SlideStart,
    Slide,
}

/// SpEffect moveType of slowed movement (water's 4100, slime shots' 5230): MoveParam 1005.
pub const SLOWED: i64 = 4;
/// MoveParam row 1005's walkF and escapeF (see [`Clips::slow_walk`]).
pub const SLOW_MOVES: [u32; 2] = [300, 730];

/// Clip indices (into `Character::anims.clips`) used by the hero.
#[derive(Debug, Clone, Default)]
pub struct Clips {
    pub idle: Option<usize>,
    pub walk: Option<usize>,
    pub run: Option<usize>,
    pub sprint: Option<usize>,
    pub roll: Option<usize>,
    pub backstep: Option<usize>,
    /// DS1's fall (1500: upright, arms up, legs hanging) and its landings by weight: 1750
    /// light, 1755 medium, 1760 heavy (a hand to the ground). Each weapon style has its own
    /// (a02_1500 ...). Not 7030-7048: those are the ladder's hold, hits and swings.
    pub fall: Option<usize>,
    pub land: Option<usize>,
    pub land_mid: Option<usize>,
    pub land_heavy: Option<usize>,
    /// DS1's fall to death: the flail once the drop can't be survived (a00_6066, a loop) and
    /// the impact that kills (6067: the death cry, the thud). Both carry the death clips'
    /// markers (TAE event 0 types 55 and 95, as 6000 and 6001).
    pub fall_death: Option<usize>,
    pub fall_dead: Option<usize>,
    /// Walking through a fog gate (a00_7410: 3 s, a slow push of 2.19 m with an arm raised).
    pub fog_walk: Option<usize>,
    /// Slowed movement (SpEffect moveType [`SLOWED`]: water, swamp, slime): MoveParam row 1005
    /// "プレイヤー毒沼（移動速度低下）" (player, poison swamp, movement slowed) walks with walkF
    /// 0300 (a heavier walk) and dodges with escapeF 0730 (a lurch of 0.5 m); dashF is -1,
    /// so no run. Its superDash 0710 is a roll, unverified as a sprint: slowed, the hero walks.
    pub slow_walk: Option<usize>,
    pub slow_roll: Option<usize>,
    /// The slowed walk's own speed (m/s, from 0300's root motion: 1.62).
    pub slow_speed: f32,
    /// The weapon's special swings: forward + R1 kick (3100: a PC behaviour strike, 410 ->
    /// AtkParam_Pc 210, the guard breaker), forward + R2 jump attack (3600), R1 while
    /// sprinting (3500), R1 out of a roll (3900).
    pub kick: Option<usize>,
    pub jump_attack: Option<usize>,
    pub run_attack: Option<usize>,
    pub roll_attack: Option<usize>,
    /// Plunging attack: start, falling loop, landing impact (the weapon's 3800, 3801, 3810).
    pub plunge: Option<[usize; 3]>,
    pub jump: Option<usize>,
    pub hit: Option<usize>,
    pub death: Option<usize>,
    /// Ladder climbing, alternating hands: up (a00_7011/7012) and down (7021/7022).
    pub climb_up: Vec<usize>,
    pub climb_down: Vec<usize>,
    /// DS1's whole ladder set (mounts, rungs by hand, exits, holds).
    pub ladder: LadderClips,
    /// Right-hand light attack chain (R1: 3000, 3001, 3002).
    pub attacks: Vec<usize>,
    /// Right-hand heavy attack chain (R2: 3300, 3301; the clips with their own TAE hit windows
    /// and judges, e.g. a23_3300 judge 100 vs 3000's 0).
    pub heavy: Vec<usize>,
    /// Locomotion speeds (walk, run, sprint) in m/s.
    pub speed: [f32; 3],
    /// Directional sets (a00_0200.., 0500.., 0700.., 2000..): lock-on walks/runs, rolls and
    /// small hit reactions, each with its root-motion direction in the facing frame.
    pub strafe_walk: Vec<(usize, [f32; 2])>,
    pub strafe_run: Vec<(usize, [f32; 2])>,
    pub rolls: Vec<(usize, [f32; 2])>,
    /// Small hits front, back, left, right (DS1 ordering of 2000..2003).
    pub hits: [Option<usize>; 4],
    /// Shield clips from the left weapon's motion group.
    pub guard_hit: Option<usize>,
    /// Held block pose (layered over the upper body while guarding): a12_0000, the shield
    /// raised in front of chest and face (matching the DS1 block).
    pub guard_pose: Option<usize>,
    pub guard_break: Option<usize>,
    pub parry: Option<usize>,
    pub backstab: Option<usize>,
    pub riposte: Option<usize>,
    /// The Estus drink ([`DRINK_CLIPS`]); all three or none.
    pub drink: Option<[usize; 3]>,
    /// Resting at a bonfire ([`REST_CLIPS`]); all three or none.
    pub rest: Option<[usize; 3]>,
    /// Gestures in Start-menu order ([`GESTURE_CLIPS`]).
    pub gestures: Vec<Option<usize>>,
    /// Map-script animations ([`EVENT_CLIPS`]) by id.
    pub events: Vec<(i32, usize)>,
    /// Cast clips ([`CAST_CLIPS`] + 0..30) by id.
    pub casts: Vec<(u32, usize)>,
    /// A crossbow in the left hand: its L1 shot (a46_5000).
    pub left_shot: Option<usize>,
    /// [`USE_CLIPS`] in order (None where missing).
    pub uses: Vec<Option<usize>>,
    /// Upper-body bones (spine and above) for the layered guard pose.
    pub upper: Vec<bool>,
    /// Roll/backstep sets per equip-load tier (light, mid, fat, overloaded; see
    /// [`crate::equip::roll_tier`]). `roll`, `rolls` and `backstep` hold the active one.
    pub tiers: Vec<RollSet>,
}

/// Roll and backstep clips of one equip-load tier.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RollSet {
    pub roll: Option<usize>,
    pub rolls: Vec<(usize, [f32; 2])>,
    pub backstep: Option<usize>,
}

/// First roll clip of each tier (a00_0700 light, 0710 mid, 0720 fat, 0730 overloaded flop)
/// and its backstep (0761 is the heavy one). Inferred from the clips' TAE windows.
const ROLL_TIERS: [(u32, u32); 4] = [(700, 760), (710, 760), (720, 761), (730, 761)];

/// Root-motion direction (unit XZ in the facing frame, +Z forward) of each existing clip.
fn directional(chr: &mut Character, groups: &[u32], ids: &[u32]) -> Vec<(usize, [f32; 2])> {
    ids.iter()
        .filter_map(|&id| {
            let i = chr.anims.find(groups, id)?;
            let c = &chr.anims.clips[i];
            let d = root_delta(c, 0.0, c.duration, 0.0);
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            (l > 0.05).then(|| (i, [d[0] / l, d[1] / l]))
        })
        .collect()
}

/// Clip of `set` whose root motion best matches the facing-frame direction `dir`.
fn best_dir(set: &[(usize, [f32; 2])], dir: [f32; 2]) -> Option<usize> {
    set.iter().max_by(|a, b| (a.1[0] * dir[0] + a.1[1] * dir[1]).total_cmp(&(b.1[0] * dir[0] + b.1[1] * dir[1]))).map(|c| c.0)
}

/// Bones from the first spine bone above the pelvis upwards (DS1 names "Spine1"/"Spine").
pub fn upper_body_mask(sk: &crate::hkx::Skeleton) -> Vec<bool> {
    let root = ["Spine1", "Spine 1", "Spine"].iter().find_map(|n| sk.bone(n));
    let mut m = vec![false; sk.bones.len()];
    if let Some(r) = root {
        for i in 0..m.len() {
            let mut b = i as i16;
            while b >= 0 {
                if b as usize == r {
                    m[i] = true;
                    break;
                }
                b = sk.parents.get(b as usize).copied().unwrap_or(-1);
            }
        }
    }
    m
}

/// Horizontal root-motion speed of a looping clip.
pub fn clip_speed(c: &Clip) -> Option<f32> {
    let r = c.root_at(c.duration);
    let d = (r[0] * r[0] + r[2] * r[2]).sqrt();
    (c.duration > 0.0 && d > 0.05).then(|| d / c.duration)
}

impl Clips {
    /// Player clip ids (from the survey, confirmed by root motion and TAE windows): 0000 idle,
    /// 0200 walk, 0500 run, 0510 sprint, 0700 roll, 0760 backstep, 0900 running jump,
    /// 2000 light hit, 2100 death, 3000.. light attack chain, 1500 fall loop, 1750/1755/1760
    /// light/medium/heavy landing, 7011/7012 ladder up (0.5 m each), 7021/7022 ladder down.
    pub fn resolve(chr: &mut Character, groups: &[u32]) -> Clips {
        Self::resolve_grip(chr, groups, 0)
    }

    /// The hero's clips for loadout `l`: one-handed with the shield's guard, and (when the
    /// weapon can be two-handed) the two-handed set (Y): the stance group first, the swings at
    /// +1000 and the weapon's own guard (its guard pose, no parry).
    pub fn grips(chr: &mut Character, l: &crate::character::Loadout) -> (Clips, Option<Clips>) {
        let mut one = Clips::resolve(chr, &l.motion_groups).with_shield(chr, l.left_motion_group);
        let two = l.both_hand_group.map(|g| {
            let groups: Vec<u32> = std::iter::once(g).chain(l.motion_groups.iter().copied()).collect();
            let mut c = Clips::resolve_grip(chr, &groups, 1000).with_shield(chr, l.motion_groups.first().copied().filter(|&m| m > 0));
            c.guard_pose = l.both_hand_guard.and_then(|g| chr.anims.find(&[g], 0)).or(c.guard_pose);
            c.parry = None;
            c
        });
        // A bow or crossbow's swings are its shots (a44_4000 two-handed; a46_3000 / 4000): a00
        // has no attack clips to fall back on, so a one-handed bow has none, as in DS1 ("Bows
        // can only be fired while held with both hands", fextralife). A crossbow in the left
        // hand fires with L1 (a46_5000); a bow there can't (no clip).
        one.left_shot = l.left_motion_group.filter(|_| l.ranged[1]).and_then(|g| chr.anims.find(&[g], 5000));
        (one, two)
    }


    /// [`resolve`](Self::resolve) with the swing ids (30xx-39xx) shifted by `off`: 1000 for
    /// the two-handed moveset.
    pub fn resolve_grip(chr: &mut Character, groups: &[u32], off: u32) -> Clips {
        let a = &mut chr.anims;
        // A swing the grip lacks (no two-handed riposte 4201) falls back to the one-handed one.
        let w = |a: &mut crate::character::AnimLib, id: u32| a.find(groups, id + off).or_else(|| a.find(groups, id));
        let mut c = Clips {
            idle: a.find(groups, 0),
            walk: a.find(groups, 200),
            run: a.find(groups, 500),
            // 0510 is the straight sprint; 0530/0531 and 0535/0536 lean into left/right turns
            // (0535 would sprint bent over to one side).
            sprint: a.find(groups, 510),
            roll: a.find(groups, 700),
            backstep: a.find(groups, 760).or_else(|| a.find(groups, 701)),
            fall: a.find(groups, 1500),
            land: a.find(groups, 1750),
            land_mid: a.find(groups, 1755),
            land_heavy: a.find(groups, 1760),
            fall_death: a.find(groups, 6066),
            fall_dead: a.find(groups, 6067),
            fog_walk: a.find(groups, 7410),
            kick: w(a, 3100),
            jump_attack: w(a, 3600),
            run_attack: w(a, 3500),
            roll_attack: w(a, 3900),
            plunge: (|| Some([w(a, 3800)?, w(a, 3801)?, w(a, 3810)?]))(),
            jump: a.find(groups, 900),
            hit: a.find(groups, 2000),
            death: a.find(groups, 2100),
            climb_up: [7011, 7012].iter().filter_map(|&i| a.find(groups, i)).collect(),
            climb_down: [7021, 7022].iter().filter_map(|&i| a.find(groups, i)).collect(),
            ladder: LadderClips {
                mount_bottom: a.find(groups, 7010),
                mount_top: a.find(groups, 7020),
                up: [7011, 7012].map(|i| a.find(groups, i)),
                down: [7021, 7022].map(|i| a.find(groups, i)),
                exit_top: [7013, 7014].map(|i| a.find(groups, i)),
                exit_bottom: [7023, 7024].map(|i| a.find(groups, i)),
                hold: [7030, 7040].map(|i| a.find(groups, i)),
                slide: [7000, 7001, 7002].map(|i| a.find(groups, i)),
            },
            attacks: [3000, 3001, 3002].iter().filter_map(|&i| w(a, i)).collect(),
            heavy: [3300, 3301].iter().filter_map(|&i| w(a, i)).collect(),
            speed: FALLBACK_SPEED,
            hits: [2000, 2001, 2002, 2003].map(|i| a.find(groups, i)),
            // ThrowParam: every player backstab uses 3400, every riposte 3201.
            backstab: w(a, 3400),
            riposte: w(a, 3201),
            ..Default::default()
        };
        let drink = DRINK_CLIPS.map(|i| chr.anims.find(groups, i));
        c.drink = drink.iter().all(Option::is_some).then(|| drink.map(Option::unwrap));
        let rest = REST_CLIPS.map(|i| chr.anims.find(groups, i));
        c.rest = rest.iter().all(Option::is_some).then(|| rest.map(Option::unwrap));
        c.gestures = GESTURE_CLIPS.iter().map(|&(_, i)| chr.anims.find(groups, i)).collect();
        c.uses = USE_CLIPS.iter().map(|&(_, i)| chr.anims.find(groups, i)).collect();
        c.events = EVENT_CLIPS.iter().filter_map(|&i| chr.anims.find(groups, i).map(|c| (i as i32, c))).collect();
        c.casts = CAST_CLIPS.iter().flat_map(|&b| b..b + 30).filter_map(|i| chr.anims.find(groups, i).map(|c| (i, c))).collect();
        c.strafe_walk = directional(chr, groups, &[200, 201, 202, 203]);
        c.strafe_run = directional(chr, groups, &[500, 501, 502, 503]);
        c.rolls = directional(chr, groups, &[700, 701, 702, 703]);
        c.tiers = ROLL_TIERS
            .iter()
            .map(|&(r, b)| RollSet { roll: chr.anims.find(groups, r), rolls: directional(chr, groups, &[r, r + 1, r + 2, r + 3]), backstep: chr.anims.find(groups, b) })
            .collect();
        if let Some(t) = c.tiers.first_mut() {
            t.backstep = c.backstep;
        }
        c.upper = upper_body_mask(&chr.skeleton);
        let a = &mut chr.anims;
        for (k, clip) in [c.walk, c.run, c.sprint].into_iter().enumerate() {
            if let Some(s) = clip.and_then(|i| clip_speed(&a.clips[i])) {
                c.speed[k] = s;
            }
        }
        c.slow_walk = a.find(groups, SLOW_MOVES[0]);
        c.slow_roll = a.find(groups, SLOW_MOVES[1]);
        c.slow_speed = c.slow_walk.and_then(|i| clip_speed(&a.clips[i])).unwrap_or(c.speed[0]);
        crate::logln!("hero clips: {c:?}");
        c
    }

    /// Makes equip-load tier `t` the active roll set; a tier without clips falls back to the
    /// next lighter one. Returns the tier used (0 when no tiers are known).
    pub fn set_tier(&mut self, t: usize) -> usize {
        let Some(k) = (0..self.tiers.len().min(t + 1)).rev().find(|&k| self.tiers[k].roll.is_some()) else { return 0 };
        let set = self.tiers[k].clone();
        self.roll = set.roll;
        self.rolls = set.rolls;
        self.backstep = set.backstep.or(self.tiers[0].backstep).or(self.backstep);
        k
    }

    /// Guard/parry clips of the left-hand weapon's motion group (shield a48: 5150 guard
    /// hit, 5200 guard break, 5100 parry), falling back to the generic a00_0110 parry.
    pub fn with_shield(mut self, chr: &mut Character, left: Option<u32>) -> Clips {
        let groups: Vec<u32> = left.into_iter().chain([0]).collect();
        let a = &mut chr.anims;
        self.guard_hit = a.find(&groups, 5150);
        self.guard_pose = a.find(&[GUARD_POSE_GROUP], 0);
        self.guard_break = a.find(&groups, 5200);
        self.parry = a.find(&groups, 5100).or_else(|| a.find(&[0], 110));
        crate::logln!("shield clips (group {left:?}): guard pose {:?} hit {:?} break {:?} parry {:?}, upper-body bones {}", self.guard_pose, self.guard_hit, self.guard_break, self.parry, self.upper.iter().filter(|&&u| u).count());
        self
    }
}

/// World transform for a character standing at `pos` facing `yaw` (direction (sin, cos)).
pub fn model_matrix(pos: [f32; 3], yaw: f32) -> Affine {
    let (s, c) = (yaw + MODEL_YAW_OFFSET).sin_cos();
    [[c, 0.0, s, pos[0]], [0.0, 1.0, 0.0, pos[1]], [-s, 0.0, c, pos[2]]]
}

/// Skin matrices premultiplied by the instance transform (world-space skinning).
pub fn world_skin(chr: &Character, pose: &[Qs], model: &Affine) -> Vec<Affine> {
    chr.skin(pose).iter().map(|s| flver::affine_mul(model, s)).collect()
}

pub fn wrap_angle(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI
}

/// World XZ displacement of a clip's root motion between t0 and t1 for a character facing `facing`.
fn root_delta(clip: &Clip, t0: f32, t1: f32, facing: f32) -> [f32; 2] {
    let (r0, r1) = (clip.root_at(t0), clip.root_at(t1.min(clip.duration)));
    let (lx, lz) = (r1[0] - r0[0], r1[2] - r0[2]);
    let (s, co) = (facing + MODEL_YAW_OFFSET).sin_cos();
    [lx * co + lz * s, -lx * s + lz * co]
}

/// Plays a one-shot clip from the start (restarts it if already playing).
fn play_once(anim: &mut anim::Player, clip: usize, fade: f32) {
    anim.play(clip, false, fade);
    anim.time = 0.0;
}

/// Judge id of the TAE attack window covering the current animation time.
fn attack_judge(chr: &Character, anim: &anim::Player) -> Option<i32> {
    clip_events(chr, anim)?.attack_at(anim.time)
}

/// TAE events of the clip `anim` is playing.
fn clip_events<'a>(chr: &'a Character, anim: &anim::Player) -> Option<&'a crate::tae::Animation> {
    chr.anims.events(chr.anims.clip_names.get(anim.clip)?)
}

/// Whether JumpTable window `id` is open now. Clips without any window of that id fall back
/// to "after `fallback` of the clip" (1.0 = only once it has finished).
fn cancel_open(chr: &Character, anim: &anim::Player, id: i32, fallback: f32) -> bool {
    match clip_events(chr, anim).filter(|e| e.jump_start(&[id]).is_some()) {
        Some(e) => e.jump_open(id, anim.time),
        None => chr.anims.clips.get(anim.clip).is_none_or(|c| anim.time >= c.duration * fallback),
    }
}

#[derive(Debug, Clone)]
pub struct Hero {
    pub body: Body,
    /// God mode for testing (`--god`, F1): no HP loss, no stamina cost; the abyss still kills.
    pub god: bool,
    /// A woman: her voice is the female one (TAE 130 voice ids + 1, "voice-f-damage").
    pub female: bool,
    /// What a blow on him sounds like (his chest armour's material, [`crate::combat::HitSound`]).
    pub material: i64,
    /// The clip and time his clips' sounds were played up to: a clip just started at 0 plays
    /// its sounds at 0 once (the Estus gulp played twice), one started outside his update
    /// (a hurt) still plays them.
    sound_at: (usize, f32),
    /// Sounds its animations played this frame (TAE 128/129: sound type, id).
    pub sounds: Vec<(i32, i32)>,
    pub facing: f32,
    pub action: Action,
    pub anim: anim::Player,
    pub clips: Clips,
    queued: bool,
    heavy_queued: bool,
    /// Seconds since the stick was pushed from neutral (DS1's "forward and attack together":
    /// the kick and the jump attack), and the stick's last magnitude.
    push_age: f32,
    last_mag: f32,
    /// Attack pressed in the air before the fall registers (the first 0.3 s off a ledge): it
    /// becomes the plunge, or a normal swing if he lands first (a stair step).
    air_attack: bool,
    roll_queued: bool,
    /// I-frame window (clip seconds) of the current roll/backstep.
    iframes: (f32, f32),
    /// Ladder hand phase (see [`LadderClips`]) and the move in progress.
    ladder_phase: usize,
    ladder_move: Option<LadderMove>,
    pub air: f32,
    /// True while the current attack's TAE hit window (event type 1) is open.
    pub attack_active: bool,
    /// Behaviour judge id of the open attack window.
    pub judge: Option<i32>,
    /// `judge` is a BehaviorParam_PC row itself (TAE 307: the kick), not a per-weapon judge.
    pub judge_row: bool,
    /// Number of attack windows opened so far (identifies the current swing).
    pub swings: u32,
    /// Attacks that hurt the hero (not blocked or parried; status and fall damage don't
    /// count): the hit sound.
    pub hits_taken: u32,
    pub hp: f32,
    pub max_hp: f32,
    /// Physical defence (base + armour).
    pub def: f32,
    /// Magic, fire and lightning defence (base + armour).
    pub def_elem: [f32; 3],
    pub stamina: f32,
    pub max_stamina: f32,
    /// Stamina per light attack (weapon BehaviorParam_PC when known).
    pub attack_cost: f32,
    /// Stamina per heavy attack (its own BehaviorParam_PC row).
    pub heavy_cost: f32,
    /// Seconds since death.
    pub dead_time: f32,
    /// Climbable ladder sides of the current map.
    pub ladders: Vec<crate::player::Ladder>,
    pub estus: Estus,
    /// Right-hand weapon put away (TAE [`WEAPON_SHOW_EVENT`]) for an item use, e.g. the flask.
    pub right_hidden: bool,
    /// What a cast with each hand (right, left) would play now: the attuned spell's clip
    /// ([`Clips::casts`]) when that hand holds its catalyst and casts are left, set by the
    /// world each frame. R1 casts with the right hand, L1 with the left.
    pub cast: [Option<usize>; 2],
    /// The hand whose cast clip reached its [`CAST_EVENT`] this frame: the spell leaves it.
    pub cast_fired: Option<usize>,
    /// A bow or crossbow shot left this frame ([`SHOT_EVENT`]): its TAE judge and the hand
    /// (0 right, 1 left); the world fires the arrow or bolt.
    pub shot_fired: Option<(i32, usize)>,
    /// The item clip reached its TAE 65 this frame: the world throws or uses the item.
    pub item_fired: bool,
    /// The hand casting now.
    pub cast_hand: usize,
    /// L1 held last frame (a press casts with the left hand).
    guard_held: bool,
    /// Lock-on target position (set by `game::World` each tick).
    pub lock_on: Option<[f32; 3]>,
    /// Equipped shield's guard (None: cannot block); two-handing, the weapon's own.
    pub guard: Option<crate::combat::Guard>,
    /// Two-handing the right weapon (Y): `clips` and `guard` are then the two-handed ones and
    /// `other_grip` / `other_guard` hold the one-handed ones (and the other way round).
    pub two_handed: bool,
    pub other_grip: Option<Box<Clips>>,
    pub other_guard: Option<crate::combat::Guard>,
    /// Equip-load tier (roll set) for whichever grip is in hand.
    tier: usize,
    /// Shield raised this frame, and the layered guard pose weight (0..1).
    pub guarding: bool,
    pub guard_w: f32,
    /// True while the parry clip's TAE window is open.
    pub parry_open: bool,
    /// Poise (armour saDurability sum); resets after `POISE_RESET` without hits.
    pub poise: f32,
    pub max_poise: f32,
    poise_timer: f32,
    /// Active SpEffects and status gauges (resistances from armour, see `play.rs`).
    pub effects: crate::speffect::Effects,
    /// Equip load over 100%: walking only (and the overloaded roll).
    pub overloaded: bool,
    /// Walking through a fog gate (EMEVD anim 7410): (direction, metres left). The hero walks
    /// on through the fog's collision at walking pace and ignores input until through.
    pub fog_walk: Option<([f32; 2], f32)>,
}

/// Fog-gate walk pace (m/s) for a body without DS1's fog clip (a00_7410 paces the hero).
pub const FOG_WALK_SPEED: f32 = 1.7;
/// How far the fog-gate walk carries the hero: past the fog's collision.
pub const FOG_WALK_DIST: f32 = 2.5;

/// Outcome of an incoming hit (see [`Hero::receive`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitResult {
    Ignored,
    Parried,
    Blocked,
    GuardBroken,
    Hurt,
}

/// Half-angle (radians) in front of the hero covered by the raised shield / a parry.
pub const GUARD_HALF_ANGLE: f32 = 1.3;
pub const PARRY_HALF_ANGLE: f32 = 1.2;
/// Stamina of the shield parry (BehaviorParam_PC 104800450 -> heater shield parry: 15).
pub const PARRY_COST: f32 = 15.0;
/// Stamina regeneration factor with the shield raised (approximation of DS1's slower regen).
pub const GUARD_REGEN: f32 = 0.2;
/// Seconds without being hit after which poise refills (approximation).
pub const POISE_RESET: f32 = 5.0;
/// Base poison/toxic/bleed/curse resistance of an unarmoured hero when the params have no
/// curves (unit tests); the game's come from [`crate::progress::base_resist`].
pub const HERO_RESIST: [f32; 4] = [30.0; 4];
/// Animation group of the held block pose (`a12_0000`, archive `c0000_a1x`).
pub const GUARD_POSE_GROUP: u32 = 12;
/// Clip time sampled from the block pose clip.
pub const GUARD_HOLD_T: f32 = 0.5;
/// Clip time of the guard-hit clip used as the held guard pose when the block pose is missing.
pub const GUARD_POSE_T: f32 = 0.2;

impl Hero {
    pub fn new(pos: [f32; 3], facing: f32, clips: Clips) -> Hero {
        let mut anim = anim::Player::default();
        if let Some(i) = clips.idle {
            anim.play(i, true, 0.0);
        }
        Hero {
            body: Body::new(pos),
            god: false,
            female: false,
            material: crate::combat::FLESH_MATERIAL,
            sound_at: (usize::MAX, 0.0),
            sounds: Vec::new(),
            facing,
            action: Action::Idle,
            anim,
            clips,
            queued: false,
            heavy_queued: false,
            push_age: f32::MAX,
            last_mag: 0.0,
            air_attack: false,
            roll_queued: false,
            iframes: ROLL_IFRAMES,
            ladder_phase: 0,
            ladder_move: None,
            air: 0.0,
            attack_active: false,
            judge: None,
            judge_row: false,
            swings: 0,
            hits_taken: 0,
            hp: 500.0,
            max_hp: 500.0,
            def: 50.0,
            def_elem: [50.0; 3],
            stamina: 100.0,
            max_stamina: 100.0,
            attack_cost: ATTACK_COST,
            heavy_cost: ATTACK_COST * HEAVY_COST_FACTOR,
            dead_time: 0.0,
            ladders: Vec::new(),
            estus: Estus::default(),
            right_hidden: false,
            cast: [None; 2],
            cast_fired: None,
            shot_fired: None,
            item_fired: false,
            cast_hand: 0,
            guard_held: false,
            lock_on: None,
            guard: None,
            two_handed: false,
            other_grip: None,
            other_guard: None,
            tier: 0,
            guarding: false,
            guard_w: 0.0,
            parry_open: false,
            poise: 0.0,
            max_poise: 0.0,
            poise_timer: 0.0,
            effects: crate::speffect::Effects::with_resist(HERO_RESIST),
            overloaded: false,
            fog_walk: None,
        }
    }

    /// Knocks the hero `dist` metres along `dir` (XZ) over the ground (AtkParam knockbackDist),
    /// timed by `time` (the hit's [`crate::combat::Attack::knock_time`]), further if it carries
    /// him off an edge. Poise doesn't stop it; a ladder does, and so does a scripted clip or a
    /// backstab (the mimic's bite holds him in its mouth).
    pub fn knock_back(&mut self, dir: [f32; 2], dist: f32, time: (f32, f32)) {
        let l = dir[0].hypot(dir[1]);
        if l < 1e-4 || dist <= 0.0 || self.body.climbing.is_some() || matches!(self.action, Action::Event | Action::Throw) {
            return;
        }
        self.body.knock(dir, dist, time);
        crate::logln!("hero: knocked {dist:.2} m towards ({:.2}, {:.2})", dir[0] / l, dir[1] / l);
    }

    /// Applies the equip-load roll tier (see [`crate::equip::roll_tier`]).
    pub fn set_load(&mut self, tier: usize) {
        self.tier = tier;
        self.clips.set_tier(tier);
        self.overloaded = tier >= 3;
    }

    /// Y: two-hands the right weapon, or goes back to one hand (stance, swings and guard all
    /// change; the current loop restarts in the new stance). False when the weapon can't.
    pub fn toggle_grip(&mut self) -> bool {
        let Some(other) = self.other_grip.as_mut() else { return false };
        std::mem::swap(&mut self.clips, other);
        std::mem::swap(&mut self.guard, &mut self.other_guard);
        self.two_handed = !self.two_handed;
        self.clips.set_tier(self.tier);
        crate::logln!("hero: {} the weapon", if self.two_handed { "two-handing" } else { "one-handing" });
        if let Some(c) = self.loop_for(self.action) {
            self.anim.play(c, true, 0.2);
        }
        true
    }

    pub fn model(&self) -> Affine {
        model_matrix(self.body.pos, self.facing)
    }

    pub fn dead(&self) -> bool {
        self.action == Action::Death
    }

    /// Fallen far enough that the landing kills ([`crate::player::FALL_LETHAL`]; never in god
    /// mode, whom falls don't hurt).
    fn lethal_drop(&self) -> bool {
        !self.god && self.body.fall_from - self.body.pos[1] >= crate::player::FALL_LETHAL
    }

    /// Standing or moving on the ground, so free to switch weapons or use an item.
    pub fn free(&self) -> bool {
        matches!(self.action, Action::Idle | Action::Walk | Action::Run | Action::Sprint) && self.body.grounded && self.body.climbing.is_none() && self.estus.drinking <= 0.0
    }

    /// True during the roll/backstep invulnerability frames and backstabs/ripostes.
    pub fn invulnerable(&self) -> bool {
        self.action == Action::Throw || matches!(self.action, Action::Roll | Action::Backstep) && (self.iframes.0..self.iframes.1).contains(&self.anim.time)
    }

    /// Whether the hero can start a new action (backstab/riposte) this frame.
    pub fn can_act(&self) -> bool {
        !self.dead() && self.body.grounded && self.body.climbing.is_none() && self.stamina > 0.0 && self.estus.drinking <= 0.0 && matches!(self.action, Action::Idle | Action::Walk | Action::Run | Action::Sprint)
    }

    /// Starts a backstab/riposte facing `yaw` (victim handled by the world).
    pub fn start_throw(&mut self, riposte: bool, yaw: f32) -> bool {
        let clip = if riposte { self.clips.riposte } else { self.clips.backstab };
        if !self.start(Action::Throw, clip, 0.1) {
            return false;
        }
        self.facing = yaw;
        self.stamina -= self.attack_cost;
        self.attack_active = false;
        self.judge = None;
        true
    }

    /// Facing-relative angle of a point (0 = straight ahead, positive = left/right per yaw sign).
    fn rel_angle(&self, p: [f32; 3]) -> f32 {
        wrap_angle((p[0] - self.body.pos[0]).atan2(p[2] - self.body.pos[2]) - self.facing)
    }

    /// Incoming attack from an attacker at `from`: parry window, shield guard (cut rate and
    /// stability), poise and directional hit reactions.
    pub fn receive(&mut self, atk: &crate::combat::Attack, from: [f32; 3]) -> (HitResult, f32) {
        let r = self.receive_hit(atk, from);
        if r.0 == HitResult::Hurt {
            self.hits_taken += 1;
        }
        r
    }

    fn receive_hit(&mut self, atk: &crate::combat::Attack, from: [f32; 3]) -> (HitResult, f32) {
        if self.dead() || self.invulnerable() {
            return (HitResult::Ignored, 0.0);
        }
        let ang = self.rel_angle(from);
        if self.parry_open && ang.abs() < PARRY_HALF_ANGLE {
            return (HitResult::Parried, 0.0);
        }
        let guarding = self.guarding || self.action == Action::GuardHit;
        if let (true, Some(g)) = (guarding && ang.abs() < GUARD_HALF_ANGLE, self.guard) {
            let (hp, st) = crate::combat::guarded(atk, self.def, self.def_elem, &g);
            let hp = hp * self.effects.mods().dmg_cut;
            self.stamina -= st;
            if hp >= self.hp {
                self.take(hp);
                return (HitResult::Hurt, hp);
            }
            self.hp -= hp;
            self.attack_active = false;
            self.judge = None;
            if self.stamina <= 0.0 {
                self.stamina = 0.0;
                self.guarding = false;
                if !self.start(Action::GuardBreak, self.clips.guard_break.or(self.clips.hit), 0.05) {
                    self.take(0.0);
                }
                return (HitResult::GuardBroken, hp);
            }
            self.start(Action::GuardHit, self.clips.guard_hit, 0.05);
            return (HitResult::Blocked, hp);
        }
        let dmg = crate::combat::hit_damage(atk, self.def, self.def_elem) * self.effects.mods().dmg_cut;
        self.poise_timer = 0.0;
        self.poise -= atk.poise_dmg;
        let stagger = self.poise <= 0.0;
        if stagger {
            self.poise = self.max_poise;
        }
        if stagger || dmg >= self.hp {
            // Directional reaction: front, back, left, right.
            let k = if ang.abs() < std::f32::consts::FRAC_PI_4 {
                0
            } else if ang.abs() > 3.0 * std::f32::consts::FRAC_PI_4 {
                1
            } else if ang > 0.0 {
                2
            } else {
                3
            };
            let saved = self.clips.hit;
            self.clips.hit = self.clips.hits[k].or(saved);
            self.take(dmg);
            self.clips.hit = saved;
        } else {
            self.hp -= dmg;
            crate::logln!("hero: poise holds ({:.0} left)", self.poise);
        }
        (HitResult::Hurt, dmg)
    }

    /// Local pose with the raised-shield upper body layered over the current clip.
    pub fn pose(&self, chr: &Character) -> Vec<Qs> {
        let mut p = self.anim.pose(&chr.skeleton, &chr.anims.clips);
        let held = self.clips.guard_pose.and_then(|g| chr.anims.clips.get(g)).map(|g| (g, GUARD_HOLD_T.min(g.duration)));
        if let (true, Some((g, t))) = (self.guard_w > 0.0, held.or_else(|| self.clips.guard_hit.and_then(|g| chr.anims.clips.get(g)).map(|g| (g, GUARD_POSE_T)))) {
            let mut up = chr.skeleton.ref_pose.clone();
            g.sample(t, &mut up);
            for ((a, b), _) in p.iter_mut().zip(&up).zip(&self.clips.upper).filter(|(_, m)| **m) {
                *a = anim::blend(a, b, self.guard_w);
            }
        }
        p
    }

    /// Applies a SpEffect (hit, item or event) and its immediate HP/stamina change.
    pub fn apply_effect(&mut self, def: &crate::speffect::Def) -> crate::speffect::Outcome {
        if self.dead() {
            return crate::speffect::Outcome::Resisted;
        }
        let (o, c) = self.effects.apply(def, self.max_hp);
        crate::logln!("hero: speffect {} {o:?}", def.id);
        self.effect_change(c);
        o
    }

    /// Renews an effect of the ground underfoot (every frame for water's slowdown): as
    /// [`Hero::apply_effect`], without logging each frame.
    pub fn ground_effect(&mut self, def: &crate::speffect::Def) {
        if self.dead() {
            return;
        }
        let (_, c) = self.effects.apply(def, self.max_hp);
        self.effect_change(c);
    }

    /// Advances SpEffects: poison/toxic/bleed ticks, regeneration, curse's HP cap.
    pub fn tick_effects(&mut self, dt: f32) {
        if self.dead() {
            return;
        }
        let c = self.effects.update(dt, self.max_hp);
        self.effect_change(c);
    }

    /// Damage from an effect's own attack (lava's burn): no flinch, as status damage; it can
    /// kill.
    pub fn effect_damage(&mut self, hp: f32) {
        if !self.dead() {
            self.effect_change(crate::speffect::Change { hp, stamina: 0.0 });
        }
    }

    /// Effective max HP (curse halves it).
    pub fn hp_cap(&self) -> f32 {
        self.max_hp * self.effects.mods().max_hp_rate
    }

    /// Status damage never flinches; it can kill.
    fn effect_change(&mut self, c: crate::speffect::Change) {
        self.stamina = (self.stamina - c.stamina).clamp(0.0, self.max_stamina);
        self.hp = (self.hp - if self.god { c.hp.min(0.0) } else { c.hp }).min(self.hp_cap());
        if self.hp <= 0.0 {
            self.hp = 0.0;
            crate::logln!("hero: died (status)");
            self.dead_time = 0.0;
            self.attack_active = false;
            self.judge = None;
            if !self.start(Action::Death, self.clips.death, 0.1) {
                self.action = Action::Death;
            }
        }
    }

    /// Applies damage. Returns false when ignored (dead or invulnerable).
    pub fn hurt(&mut self, dmg: f32) -> bool {
        if self.dead() || self.invulnerable() {
            return false;
        }
        self.take(dmg);
        true
    }

    /// Falls to his death (through one of DS1's fall-death planes): dies whatever his i-frames
    /// (god mode still keeps him alive).
    pub fn fall_to_death(&mut self) {
        if !self.dead() {
            crate::logln!("hero: fell to his death at {:?}", self.body.pos);
            self.take(self.hp + self.max_hp);
        }
    }

    /// Applies damage regardless of i-frames (falls, abyss).
    fn take(&mut self, dmg: f32) {
        let dmg = if self.god { 0.0 } else { dmg };
        self.hp = (self.hp - dmg).max(0.0);
        self.attack_active = false;
        self.judge = None;
        if self.hp <= 0.0 {
            crate::logln!("hero: died");
            self.dead_time = 0.0;
            if !self.start(Action::Death, self.clips.death, 0.1) {
                self.action = Action::Death;
            }
        } else if self.body.climbing.is_none() && self.action != Action::Event {
            // A scripted clip (the mimic's bite) carries on through its own hits.
            self.start(Action::Hit, self.clips.hit, 0.05);
        }
    }

    /// Restores the hero at `pos` with full HP and stamina.
    pub fn respawn(&mut self, pos: [f32; 3], facing: f32) {
        self.body = Body::new(pos);
        self.facing = facing;
        self.hp = self.max_hp;
        self.stamina = self.max_stamina;
        self.dead_time = 0.0;
        self.estus.refill();
        self.effects.clear_all();
        self.attack_active = false;
        self.judge = None;
        self.poise = self.max_poise;
        self.guarding = false;
        self.guard_w = 0.0;
        self.parry_open = false;
        self.lock_on = None;
        self.start(Action::Idle, self.clips.idle, 0.0);
        self.action = Action::Idle;
    }

    /// Taken to `pos` alive (the Homeward Bone): standing idle there, HP, Estus and effects as
    /// they were.
    pub fn warp(&mut self, pos: [f32; 3], facing: f32) {
        self.body = Body::new(pos);
        self.facing = facing;
        self.attack_active = false;
        self.judge = None;
        self.guarding = false;
        self.lock_on = None;
        self.start(Action::Idle, self.clips.idle, 0.0);
        self.action = Action::Idle;
    }

    /// Plays gesture `i` ([`GESTURE_CLIPS`]) when the hero is free: standing or moving on the
    /// ground, not mid-action, climbing, walking through fog or dead. False if it can't.
    pub fn gesture(&mut self, i: usize) -> bool {
        let free = matches!(self.action, Action::Idle | Action::Walk | Action::Run | Action::Sprint);
        if !free || self.dead() || !self.body.grounded || self.body.climbing.is_some() || self.fog_walk.is_some() {
            return false;
        }
        let ok = self.start(Action::Gesture, self.clips.gestures.get(i).copied().flatten(), 0.2);
        if ok {
            self.attack_active = false;
            self.judge = None;
            crate::logln!("hero: gesture {}", GESTURE_CLIPS.get(i).map_or("?", |g| g.0));
        }
        ok
    }

    /// Starts using an item whose `goodsUseAnim` is `anim` ([`USE_CLIPS`]) when the hero is
    /// free, as a gesture; false if he can't or has no such clip.
    pub fn use_goods(&mut self, anim: i64) -> bool {
        let free = matches!(self.action, Action::Idle | Action::Walk | Action::Run | Action::Sprint);
        if !free || self.dead() || !self.body.grounded || self.body.climbing.is_some() || self.fog_walk.is_some() {
            return false;
        }
        let Some(clip) = USE_CLIPS.iter().position(|u| u.0 == anim).and_then(|k| self.clips.uses.get(k).copied().flatten()) else { return false };
        let ok = self.start(Action::Item, Some(clip), 0.2);
        if ok {
            self.attack_active = false;
            self.judge = None;
            self.item_fired = false;
        }
        ok
    }

    /// EMEVD ForceAnimationPlayback on the player ([`EVENT_CLIPS`]); false without the clip.
    pub fn force_anim(&mut self, id: i32) -> bool {
        let Some(c) = self.clips.events.iter().find(|e| e.0 == id).map(|e| e.1) else { return false };
        if self.dead() {
            return false;
        }
        // Already under way: an ObjAct started it and its script asks for it a frame later
        // (Anor Londo's levers: 8000 from both).
        if self.action == Action::Event && self.anim.clip == c && self.anim.time < 0.25 {
            return true;
        }
        self.attack_active = false;
        self.judge = None;
        self.guarding = false;
        self.start(Action::Event, Some(c), 0.1)
    }

    /// Sits down at a bonfire (a rest). Without the clips he stays standing; true either way
    /// once he is free to.
    pub fn sit(&mut self) -> bool {
        let free = matches!(self.action, Action::Idle | Action::Walk | Action::Run | Action::Sprint | Action::Gesture);
        if !free || self.dead() || !self.body.grounded || self.body.climbing.is_some() {
            return false;
        }
        if let Some(r) = self.clips.rest {
            self.attack_active = false;
            self.judge = None;
            self.start(Action::Rest(0), Some(r[0]), 0.2);
        }
        true
    }

    /// Seated at the bonfire (the sitting-down clip done, or no clips).
    pub fn seated(&self) -> bool {
        self.action == Action::Rest(1) || self.clips.rest.is_none()
    }

    /// Stands up from the bonfire.
    pub fn rise(&mut self) {
        if let (Action::Rest(_), Some(r)) = (self.action, self.clips.rest) {
            self.start(Action::Rest(2), Some(r[2]), 0.1);
        }
    }

    fn start(&mut self, a: Action, clip: Option<usize>, fade: f32) -> bool {
        let Some(c) = clip else { return false };
        if a != self.action {
            crate::logln!("hero: {:?} -> {:?} (clip {c})", self.action, a);
        }
        self.action = a;
        self.anim.rate = 1.0;
        // Seated at a bonfire loops until he gets up; the plunge's fall until the ground.
        if a.one_shot() && a != Action::Rest(1) && a != Action::Plunge(1) {
            play_once(&mut self.anim, c, fade);
        } else {
            self.anim.play(c, true, fade);
        }
        self.queued = false;
        self.heavy_queued = false;
        self.roll_queued = false;
        true
    }

    /// Rolls toward `wish` (or backsteps without input). I-frames come from the clip's TAE
    /// (event 307) when present.
    fn dodge(&mut self, chr: &Character, wish: [f32; 2], mag: f32) -> bool {
        let locked = self.lock_on.is_some() && mag > 0.2;
        let slow_roll = self.clips.slow_roll.filter(|_| self.effects.move_type() == SLOWED);
        let (a, clip, fallback) = if let (Some(c), true) = (slow_roll, mag > 0.2) {
            (Action::Roll, Some(c), ROLL_IFRAMES)
        } else if locked {
            let (s, c) = self.facing.sin_cos();
            let local = [wish[0] * c - wish[1] * s, wish[0] * s + wish[1] * c];
            (Action::Roll, best_dir(&self.clips.rolls, local).or(self.clips.roll), ROLL_IFRAMES)
        } else if mag > 0.2 {
            (Action::Roll, self.clips.roll, ROLL_IFRAMES)
        } else {
            (Action::Backstep, self.clips.backstep, BACKSTEP_IFRAMES)
        };
        if !self.start(a, clip, 0.08) {
            return false;
        }
        if a == Action::Roll && !locked {
            self.facing = wish[0].atan2(wish[1]);
        }
        self.iframes = clip.and_then(|c| chr.anims.clip_names.get(c)).and_then(|n| chr.anims.events(n)).and_then(|e| e.iframes()).unwrap_or(fallback);
        self.stamina -= ROLL_COST;
        self.attack_active = false;
        self.judge = None;
        true
    }

    /// Starts the next light attack of the chain (the first one outside a combo).
    /// Hides parts in `skin` (the hero's skin matrices) as the action calls for: the right
    /// weapon while put away, and the Estus Flask except while drinking with the hand free.
    pub fn hide_parts(&self, chr: &Character, skin: &mut [Affine]) {
        let flask_out = matches!(self.action, Action::Drink(_)) && self.right_hidden;
        for p in &chr.parts {
            let flask = p.name == crate::character::FLASK_PART;
            let right = p.attach.is_some_and(|b| chr.skeleton.bones.get(b).is_some_and(|n| n == "R_Weapon"));
            if (flask && !flask_out) || (right && !flask && self.right_hidden) {
                let n = p.binding.map.len().max(1);
                if let Some(s) = skin.get_mut(p.first_slot..p.first_slot + n) {
                    s.fill([[0.0; 4]; 3]);
                }
            }
        }
    }

    /// Feet heights on `l` between the mounts and the exits: `lo` after mounting from the floor,
    /// `hi` where the step off the top starts (the clips' own rises).
    fn ladder_span(&self, l: &crate::player::Ladder, clips: &[Clip]) -> (f32, f32) {
        let rise = |c: Option<usize>, d: f32| c.and_then(|c| clips.get(c)).map_or(d, |c| c.root_at(c.duration)[1].abs());
        let lo = l.base[1] + rise(self.clips.ladder.mount_bottom, 0.47);
        let hi = (l.top[1] - rise(self.clips.ladder.exit_top[0], 1.54)).max(lo);
        (lo, hi)
    }

    /// Height above the foot where the slide's landing clip starts.
    fn slide_landing(&self, clips: &[Clip]) -> f32 {
        self.clips.ladder.slide[2].and_then(|c| clips.get(c)).map_or(0.46, |c| c.root_at(c.duration)[1].abs())
    }

    /// Starts `self.ladder_move`'s clip (or holds the pose without one).
    fn begin_ladder_move(&mut self, clips: &[Clip]) {
        let Some(m) = &mut self.ladder_move else { return };
        if let Some(c) = m.clip.filter(|&c| c < clips.len()) {
            if m.kind == LadderKind::Slide {
                // The loop runs for the whole slide; its length comes from the speed.
                self.anim.play(c, true, 0.05);
            } else {
                m.dur = clips[c].duration.max(1e-3);
                play_once(&mut self.anim, c, 0.1);
            }
        }
        self.anim.rate = 1.0;
        self.facing = m.facing;
        self.body.yaw = m.facing;
    }

    /// One frame on ladder `l`: the move in progress follows its clip; between moves `up`
    /// starts the next rung or the step off, matched to the hands' phase, and `slide` (roll /
    /// B, as DS1) slides down to the foot.
    fn climb_ladder(&mut self, l: &crate::player::Ladder, up: f32, slide: bool, dt: f32, clips: &[Clip]) {
        if let Some(m) = &mut self.ladder_move {
            m.t = (m.t + dt).min(m.dur);
            let (fy, fz, yaw) = match m.clip.and_then(|c| clips.get(c)).filter(|_| m.kind != LadderKind::Slide) {
                Some(c) => {
                    let (r, e) = (c.root_at(m.t), c.root_at(c.duration));
                    let f = |k: usize| if e[k].abs() > 1e-3 { r[k] / e[k] } else { m.t / m.dur };
                    (f(1), f(2).clamp(0.0, 1.0), r[3])
                }
                None => (m.t / m.dur, m.t / m.dur, 0.0),
            };
            let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f;
            self.body.pos = [lerp(m.from[0], m.to[0], fz), lerp(m.from[1], m.to[1], fy), lerp(m.from[2], m.to[2], fz)];
            if m.kind == LadderKind::Mount {
                self.facing = wrap_angle(m.facing + yaw);
            }
            self.body.fall_from = self.body.pos[1];
            if m.t < m.dur {
                return;
            }
            let m = *m;
            self.body.pos = m.to;
            self.ladder_move = None;
            match m.kind {
                LadderKind::Mount => {
                    self.ladder_phase = 0;
                    self.facing = l.yaw;
                }
                LadderKind::Rung => self.ladder_phase ^= 1,
                LadderKind::SlideStart => {
                    let foot = l.base[1] + self.slide_landing(clips);
                    let y = self.body.pos[1];
                    self.ladder_move = Some(if y > foot + 0.05 {
                        LadderMove { kind: LadderKind::Slide, clip: self.clips.ladder.slide[1], from: m.to, to: [l.base[0], foot, l.base[2]], facing: l.yaw, t: 0.0, dur: (y - foot) / SLIDE_SPEED }
                    } else {
                        LadderMove { kind: LadderKind::ExitBottom, clip: self.clips.ladder.slide[2], from: m.to, to: l.base, facing: l.yaw, t: 0.0, dur: 0.83 }
                    });
                    self.begin_ladder_move(clips);
                    return;
                }
                LadderKind::Slide => {
                    self.ladder_move = Some(LadderMove { kind: LadderKind::ExitBottom, clip: self.clips.ladder.slide[2], from: m.to, to: l.base, facing: l.yaw, t: 0.0, dur: 0.83 });
                    self.begin_ladder_move(clips);
                    return;
                }
                LadderKind::ExitTop | LadderKind::ExitBottom => {
                    crate::logln!("hero: left ladder at {:?}", self.body.pos);
                    self.body.climbing = None;
                    self.body.grounded = true;
                    self.body.vy = 0.0;
                    self.facing = l.yaw;
                    self.air = 0.0;
                    self.start(Action::Idle, self.loop_for(Action::Idle), 0.2);
                    self.action = Action::Idle;
                    return;
                }
            }
        }
        // Between moves: the next one, or hold on.
        let (lo, hi) = self.ladder_span(l, clips);
        let y = self.body.pos[1];
        let span = hi - lo;
        let rung = if span > 0.01 { span / (span / RUNG).round().max(1.0) } else { 0.0 };
        let lc = &self.clips.ladder;
        let p = self.ladder_phase;
        let at = [l.base[0], y, l.base[2]];
        let next = if slide && y > l.base[1] + 0.05 {
            Some(LadderMove { kind: LadderKind::SlideStart, clip: lc.slide[0], from: at, to: at, facing: l.yaw, t: 0.0, dur: 0.17 })
        } else if up > 0.1 {
            Some(if y >= hi - 0.01 {
                LadderMove { kind: LadderKind::ExitTop, clip: lc.exit_top[p], from: at, to: l.top, facing: l.yaw, t: 0.0, dur: 1.67 }
            } else {
                LadderMove { kind: LadderKind::Rung, clip: lc.up[p], from: at, to: [at[0], (y + rung).min(hi), at[2]], facing: l.yaw, t: 0.0, dur: RUNG / CLIMB_SPEED }
            })
        } else if up < -0.1 {
            Some(if y <= lo + 0.01 {
                LadderMove { kind: LadderKind::ExitBottom, clip: lc.exit_bottom[p], from: at, to: l.base, facing: l.yaw, t: 0.0, dur: 1.07 }
            } else {
                LadderMove { kind: LadderKind::Rung, clip: lc.down[p], from: at, to: [at[0], (y - rung).max(lo), at[2]], facing: l.yaw, t: 0.0, dur: RUNG / CLIMB_SPEED }
            })
        } else {
            None
        };
        match next {
            Some(m) => {
                self.ladder_move = Some(m);
                self.begin_ladder_move(clips);
            }
            None => {
                if let Some(h) = lc.hold[p] {
                    if self.anim.clip != h || !self.anim.looping {
                        self.anim.play(h, true, 0.15);
                    }
                    self.anim.rate = 1.0;
                } else {
                    self.anim.rate = 0.0;
                }
            }
        }
    }

    /// The Estus heal of a clip drink (once).
    fn drink_heal(&mut self) {
        self.estus.pending = false;
        self.hp = (self.hp + self.estus.heal).min(self.max_hp);
        crate::logln!("hero: Estus heals to {:.0}/{:.0}", self.hp, self.max_hp);
    }

    /// Starts the next swing: light (R1) or heavy (R2). Each chain continues its own swings and
    /// starts over after the other kind or any other action. `Attack(n)`: n < [`HEAVY`] light,
    /// from [`HEAVY`] the heavy chain.
    fn attack(&mut self, wish: [f32; 2], mag: f32, heavy: bool) -> bool {
        // DS1's special swings: sprinting or rolling into R1, or the stick pushed forward
        // together with the button (within PUSH_WINDOW).
        let pushed = self.push_age < PUSH_WINDOW;
        let special = match (heavy, self.action) {
            (false, Action::Sprint) => self.clips.run_attack.map(|c| (RUN_ATTACK, c)),
            (false, Action::Roll) => self.clips.roll_attack.map(|c| (ROLL_ATTACK, c)),
            (false, _) if pushed => self.clips.kick.map(|c| (KICK, c)),
            (true, a) if pushed && a != Action::Sprint => self.clips.jump_attack.map(|c| (JUMP_ATTACK, c)),
            _ => None,
        };
        if let Some((n, clip)) = special {
            if mag > 0.2 && self.lock_on.is_none() {
                self.facing = wish[0].atan2(wish[1]);
            } else if let Some(t) = self.lock_on {
                self.facing = (t[0] - self.body.pos[0]).atan2(t[2] - self.body.pos[2]);
            }
            self.attack_active = false;
            self.judge = None;
            self.push_age = f32::MAX;
            self.stamina -= if heavy { self.heavy_cost } else { self.attack_cost };
            crate::logln!("hero: {}", ["kick", "jump attack", "running attack", "rolling attack"][(n - KICK) as usize]);
            return self.start(Action::Attack(n), Some(clip), 0.1);
        }
        let (chain, base) = if heavy { (&self.clips.heavy, HEAVY) } else { (&self.clips.attacks, 0) };
        let n = match self.action {
            Action::Attack(n) if n < KICK && (n >= HEAVY) == heavy => (n - base) as usize + 1,
            _ => 0,
        } % chain.len().max(1);
        let Some(&clip) = chain.get(n) else { return false };
        if let Some(t) = self.lock_on {
            self.facing = (t[0] - self.body.pos[0]).atan2(t[2] - self.body.pos[2]);
        } else if mag > 0.2 {
            self.facing = wish[0].atan2(wish[1]);
        }
        self.attack_active = false;
        self.judge = None;
        self.stamina -= if heavy { self.heavy_cost } else { self.attack_cost };
        self.start(Action::Attack(base + n as u8), Some(clip), 0.1)
    }

    /// Starts the fog-gate walk: `dist` metres straight ahead.
    pub fn start_fog_walk(&mut self, dist: f32) {
        self.fog_walk = Some(([self.facing.sin(), self.facing.cos()], dist));
        self.lock_on = None;
        self.attack_active = false;
        // DS1's own fog walk, once; without it the walk loop.
        match self.clips.fog_walk {
            Some(c) => self.anim.play(c, false, 0.2),
            None => {
                let walk = self.loop_for(Action::Walk);
                if self.action != Action::Walk || walk.is_some_and(|c| self.anim.clip != c) {
                    if let Some(c) = walk {
                        self.anim.play(c, true, 0.2);
                    }
                }
            }
        }
        self.action = Action::Walk;
    }

    /// One frame of the fog-gate walk: straight on (the fog itself collides, so no wall test),
    /// feet kept on the floor. Paced by a00_7410's own root motion between `t0` and `t1`
    /// (slow at first), stretched to the walk's length; it ends with the clip.
    fn walk_through_fog(&mut self, dt: f32, col: &Collider, clips: &[crate::anim::Clip], t0: f32, t1: f32) {
        let Some((dir, left)) = self.fog_walk else { return };
        let fog = self.clips.fog_walk.filter(|&c| c == self.anim.clip).and_then(|c| clips.get(c));
        let step = match fog {
            Some(c) if c.root_at(c.duration)[2].abs() > 0.5 => {
                if t1 >= c.duration - 1e-4 {
                    left
                } else {
                    let total = c.root_at(c.duration)[2].abs();
                    (c.root_at(t1)[2] - c.root_at(t0)[2]).abs() * FOG_WALK_DIST / total
                }
            }
            _ => FOG_WALK_SPEED * dt,
        }
        .min(left);
        let p = &mut self.body.pos;
        p[0] += dir[0] * step;
        p[2] += dir[1] * step;
        if let Some(g) = col.ground(p[0], p[2], p[1] + 0.5, 1.5) {
            p[1] = g;
        }
        self.facing = dir[0].atan2(dir[1]);
        self.fog_walk = (left - step > 1e-3).then_some((dir, left - step));
        if self.fog_walk.is_none() {
            crate::logln!("hero: through the fog at {:?}", self.body.pos);
        }
    }

    fn loop_for(&self, a: Action) -> Option<usize> {
        match a {
            Action::Walk => self.clips.walk.or(self.clips.run),
            Action::Run => self.clips.run.or(self.clips.walk),
            Action::Sprint => self.clips.sprint.or(self.clips.run),
            Action::Fall => self.clips.fall.or(self.clips.idle),
            _ => self.clips.idle,
        }
    }

    pub fn update(&mut self, c: Controls, dt: f32, col: &Collider, chr: &Character) {
        self.update_inner(c, dt, col, chr);
        let (c0, t0) = self.sound_at;
        let from = if self.anim.clip == c0 && self.anim.time >= t0 { t0 } else { -1.0 };
        self.sounds.extend(tae_sounds(chr, self.anim.clip, from, self.anim.time, i32::from(self.female)));
        self.sound_at = (self.anim.clip, self.anim.time);
        if self.god && !self.dead() {
            self.hp = self.hp.max(self.hp_cap());
            self.stamina = self.max_stamina;
        }
    }

    fn update_inner(&mut self, mut c: Controls, dt: f32, col: &Collider, chr: &Character) {
        if self.overloaded {
            c.sprint = false;
            c.walk = true;
        }
        let clips = &chr.anims.clips;
        let dt = dt.clamp(0.0, 0.1);
        let t0 = self.anim.time;
        self.anim.advance(dt, clips);
        let t1 = self.anim.time;
        if self.fog_walk.is_some() && !self.dead() {
            self.walk_through_fog(dt, col, clips, t0, t1);
            return;
        }
        let (cs, cc) = c.cam_yaw.sin_cos();
        let wish = [cs * c.mv[1] + cc * c.mv[0], cc * c.mv[1] - cs * c.mv[0]];
        let mag = (c.mv[0] * c.mv[0] + c.mv[1] * c.mv[1]).sqrt().min(1.0);
        self.push_age = if mag > 0.7 && self.last_mag <= 0.7 { 0.0 } else if mag < 0.3 { f32::MAX } else { self.push_age + dt };
        self.last_mag = mag;
        if c.two_hand && self.body.grounded && matches!(self.action, Action::Idle | Action::Walk | Action::Run) {
            self.toggle_grip();
        }
        let mut d = [0.0f32, 0.0];
        let mut jump = false;

        // A hit (or anything else) that ends the drink before its heal loses the heal.
        if !matches!(self.action, Action::Drink(_) | Action::Gesture | Action::Item) {
            if self.estus.pending {
                self.estus.pending = false;
                crate::logln!("hero: drink interrupted, no heal");
            }
            self.right_hidden = false;
        }
        let busy = matches!(self.action, Action::Roll | Action::Backstep | Action::Attack(_) | Action::Jump | Action::Throw | Action::Parry | Action::GuardBreak | Action::Drink(_) | Action::Gesture | Action::Item | Action::Event | Action::Cast) || self.estus.drinking > 0.0;
        let l1 = c.guard && !std::mem::replace(&mut self.guard_held, c.guard);
        if self.action == Action::Sprint {
            self.stamina -= SPRINT_DRAIN * dt;
        } else if !busy && !self.dead() {
            let k = if self.guarding || self.action == Action::GuardHit { GUARD_REGEN } else { 1.0 };
            self.stamina += (STAMINA_REGEN * k + self.effects.mods().stamina_regen).max(0.0) * dt;
        }
        self.poise_timer += dt;
        if self.poise_timer > POISE_RESET {
            self.poise = self.max_poise;
        }
        self.parry_open = false;
        self.stamina = self.stamina.clamp(0.0, self.max_stamina);

        if self.dead() {
            self.estus.drinking = 0.0;
        } else {
            if c.use_item && !busy && self.body.grounded && self.body.climbing.is_none() {
                if let (Some(d), true) = (self.clips.drink, self.estus.charges > 0) {
                    self.estus.charges -= 1;
                    self.estus.pending = true;
                    self.attack_active = false;
                    self.judge = None;
                    self.start(Action::Drink(0), Some(d[0]), 0.15);
                    crate::logln!("hero: drinks Estus ({} left)", self.estus.charges);
                } else if self.clips.drink.is_none() && self.estus.drink() {
                    crate::logln!("hero: drinks Estus ({} left, no drink clips)", self.estus.charges);
                }
            }
            let heal = self.estus.update(dt);
            if heal > 0.0 {
                self.hp = (self.hp + heal).min(self.max_hp);
                crate::logln!("hero: Estus heals to {:.0}/{:.0}", self.hp, self.max_hp);
            }
        }

        if let Some(i) = self.body.climbing {
            if self.dead() {
                crate::logln!("hero: let go of ladder");
                self.body.climbing = None;
                self.ladder_move = None;
                self.start(Action::Fall, self.loop_for(Action::Fall), 0.1);
                self.action = Action::Fall;
            } else if let Some(l) = self.ladders.get(i).copied() {
                // DS1's slide: dodge, or dodge held while going down (holding B to sprint up to
                // a ladder must not slide off it).
                self.climb_ladder(&l, c.mv[1], c.roll || (c.sprint && c.mv[1] < -0.1), dt, clips);
            } else {
                self.body.climbing = None;
                self.ladder_move = None;
            }
            return;
        }
        if c.interact && self.body.grounded && !busy && !self.dead() {
            let y0 = self.body.pos[1];
            if let Some(i) = self.body.try_grab(&self.ladders) {
                let l = self.ladders[i];
                let from_top = (y0 - l.top[1]).abs() < (y0 - l.base[1]).abs();
                crate::logln!("hero: grabbed ladder {i} from the {} at {:?}", if from_top { "top" } else { "bottom" }, self.body.pos);
                self.action = Action::Climb;
                self.attack_active = false;
                self.judge = None;
                self.queued = false;
                self.heavy_queued = false;
                self.roll_queued = false;
                self.ladder_phase = 0;
                let (lo, hi) = self.ladder_span(&l, clips);
                let lc = &self.clips.ladder;
                self.ladder_move = Some(if from_top {
                    // From the landing, facing the hole; the clip turns round onto the rungs.
                    let facing = wrap_angle(l.yaw + std::f32::consts::PI);
                    LadderMove { kind: LadderKind::Mount, clip: lc.mount_top, from: l.top, to: [l.base[0], hi, l.base[2]], facing, t: 0.0, dur: 2.0 }
                } else {
                    LadderMove { kind: LadderKind::Mount, clip: lc.mount_bottom, from: l.base, to: [l.base[0], lo, l.base[2]], facing: l.yaw, t: 0.0, dur: 0.83 }
                });
                self.begin_ladder_move(clips);
                return;
            }
        }

        if self.dead() {
            self.dead_time += dt;
        } else if self.action == Action::Jump {
            // Airborne: keep the sprint speed; the clip has no vertical root motion so the
            // body's jump impulse and gravity drive the height.
            let v = self.clips.speed[2];
            d = [self.facing.sin() * v * dt, self.facing.cos() * v * dt];
            if self.body.grounded && self.air == 0.0 && t1 > 0.2 {
                // Down: the clip's own landing from its landing frame, a cancellable one-shot
                // whose TAE windows let him attack, roll and move again (DS1's ~1 s of
                // recovery: a00_0900's windows open at 1.50, 1.53 and 1.60 s).
                let clip = self.anim.clip;
                self.start(Action::Land, Some(clip), 0.0);
                self.anim.time = JUMP_LANDS.max(t1);
            } else if !self.body.grounded && t1 >= JUMP_LANDS {
                // Off a ledge: still falling where the clip lands, so the fall takes over.
                self.start(Action::Fall, self.loop_for(Action::Fall), 0.15);
            }
        } else if self.action.one_shot() {
            let clip = &clips[self.anim.clip];
            d = root_delta(clip, t0, t1, self.facing);
            if self.action == Action::Parry {
                self.parry_open = attack_judge(chr, &self.anim).is_some();
            }
            if let (Action::Cast, Some(ev)) = (self.action, clip_events(chr, &self.anim)) {
                if ev.fired(t0, t1).any(|e| e.kind == CAST_EVENT) {
                    self.cast_fired = Some(self.cast_hand);
                    crate::logln!("hero: the spell leaves his {} hand", if self.cast_hand == 0 { "right" } else { "left" });
                }
            }
            if let (Action::Drink(_) | Action::Gesture | Action::Item, Some(ev)) = (self.action, clip_events(chr, &self.anim)) {
                for e in ev.fired(t0, t1) {
                    match (e.kind, e.arg_i32(0), e.arg_i32(1)) {
                        (ITEM_EFFECT_EVENT, ..) if self.action == Action::Drink(1) && self.estus.pending => self.drink_heal(),
                        (ITEM_EFFECT_EVENT, ..) if self.action == Action::Item => {
                            self.item_fired = true;
                            crate::logln!("hero: the item works at {:.2}s", e.start);
                        }
                        (WEAPON_SHOW_EVENT, 3100, k @ (5 | 6)) => {
                            self.right_hidden = k == 6;
                            crate::logln!("hero: right weapon {} at {:?} {:.2}s", if k == 6 { "away" } else { "out" }, self.action, e.start);
                        }
                        _ => {}
                    }
                }
            }
            if let (Action::Plunge(0), Some(p), true) = (self.action, self.clips.plunge, self.anim.finished(clips)) {
                self.start(Action::Plunge(1), Some(p[1]), 0.05);
            }
            if let (Action::Attack(n), Some(ev)) = (self.action, clip_events(chr, &self.anim)) {
                if let Some(e) = ev.fired(t0, t1).find(|e| e.kind == SHOT_EVENT) {
                    self.shot_fired = Some((e.arg_i32(2), usize::from(n == LEFT_SHOT)));
                    crate::logln!("hero: shot (judge {}) at {:.2}s", e.arg_i32(2), e.start);
                }
            }
            if matches!(self.action, Action::Attack(_) | Action::Throw | Action::Plunge(_)) {
                let ev = clip_events(chr, &self.anim);
                let row = ev.and_then(|e| e.pc_behavior_at(self.anim.time));
                let judge = if self.action == Action::Throw { ev.and_then(|e| e.throw_at(self.anim.time)) } else { row.or_else(|| attack_judge(chr, &self.anim)) };
                self.judge_row = row.is_some() && self.action != Action::Throw;
                if judge.is_some() && judge != self.judge {
                    self.swings += 1;
                    crate::logln!("attack {}: hit window open at {t1:.2}s (judge {judge:?})", chr.anims.clip_names.get(self.anim.clip).map_or("?", |s| s.as_str()));
                }
                self.attack_active = judge.is_some();
                self.judge = judge;
            }
            if self.action.cancellable() && !self.dead() {
                // Inputs are buffered through the clip and fire as soon as the TAE
                // JumpTable allows: 4 = attack/combo, 16 = roll, 11 = movement.
                self.queued |= c.attack;
                self.heavy_queued |= c.heavy;
                self.roll_queued |= c.roll;
                let can_act = self.stamina > 0.0 && self.estus.drinking <= 0.0 && self.body.grounded;
                if can_act && self.roll_queued && cancel_open(chr, &self.anim, 16, 0.7) {
                    if self.dodge(chr, wish, mag) {
                        crate::logln!("hero: roll cancel at {t1:.2}s");
                    }
                } else if can_act && (self.queued || self.heavy_queued) && cancel_open(chr, &self.anim, 4, 0.6) {
                    let heavy = self.heavy_queued && !self.clips.heavy.is_empty();
                    self.attack(wish, mag, heavy);
                } else if mag > 0.15 && !self.queued && !self.heavy_queued && !self.roll_queued && cancel_open(chr, &self.anim, 11, 0.8) {
                    self.attack_active = false;
                    self.judge = None;
                    let a = if c.sprint && self.stamina > 0.0 { Action::Sprint } else { Action::Run };
                    self.start(a, self.loop_for(a), 0.2);
                }
            }
            if let (Action::Drink(n), Some(d), true) = (self.action, self.clips.drink, self.anim.finished(clips)) {
                // A drink clip without the effect event heals when its drinking stage ends.
                if n == 1 && self.estus.pending {
                    self.drink_heal();
                }
                if n < 2 {
                    self.start(Action::Drink(n + 1), Some(d[n as usize + 1]), 0.05);
                }
            }
            if let (Action::Rest(0), Some(r), true) = (self.action, self.clips.rest, self.anim.finished(clips)) {
                self.start(Action::Rest(1), Some(r[1]), 0.1);
            }
            if self.action.one_shot() && self.anim.finished(clips) && !matches!(self.action, Action::Plunge(0 | 1)) {
                self.attack_active = false;
                self.judge = None;
                let a = if mag > 0.15 { Action::Run } else { Action::Idle };
                self.start(a, self.loop_for(a), 0.2);
            }
        } else {
            let grounded = self.body.grounded;
            let can_act = self.stamina > 0.0 && self.estus.drinking <= 0.0;
            if grounded && c.roll && can_act && self.action == Action::Sprint {
                let clip = self.clips.jump.or(self.loop_for(Action::Sprint));
                if self.start(Action::Jump, clip, 0.1) {
                    self.stamina -= JUMP_COST;
                    jump = true;
                    let v = self.clips.speed[2];
                    d = [self.facing.sin() * v * dt, self.facing.cos() * v * dt];
                }
            } else if !grounded && self.action != Action::Fall && (c.attack || c.heavy) && self.clips.plunge.is_some() && !self.dead() {
                // Pressed off the ledge before the fall registers: kept for the plunge.
                self.air_attack = true;
            } else if grounded && std::mem::take(&mut self.air_attack) && can_act && !self.clips.attacks.is_empty() {
                // Landed first (a stair step): the press is an ordinary swing.
                self.attack(wish, mag, false);
            } else if !grounded && self.action == Action::Fall && (c.attack || c.heavy || self.air_attack) && self.clips.plunge.is_some() && !self.dead() {
                self.air_attack = false;
                // DS1's plunging attack: attack while falling (stamina as a light swing).
                let p = self.clips.plunge.unwrap();
                if self.start(Action::Plunge(0), Some(p[0]), 0.05) {
                    crate::logln!("hero: plunging attack after {:.2}s of fall", self.air);
                    self.stamina -= self.attack_cost;
                }
            } else if grounded && c.roll && can_act {
                self.dodge(chr, wish, mag);
            } else if let Some(hand) = (0..2).find(|&h| grounded && can_act && [c.attack, l1][h] && self.cast[h].is_some()) {
                // A catalyst, talisman or flame in that hand: R1 / L1 casts the attuned spell.
                if let Some(t) = self.lock_on {
                    self.facing = (t[0] - self.body.pos[0]).atan2(t[2] - self.body.pos[2]);
                } else if mag > 0.15 {
                    self.facing = wish[0].atan2(wish[1]);
                }
                if self.start(Action::Cast, self.cast[hand], 0.1) {
                    self.cast_hand = hand;
                    self.attack_active = false;
                    self.judge = None;
                    crate::logln!("hero: casts with his {} hand", if hand == 0 { "right" } else { "left" });
                }
            } else if let (true, Some(clip)) = (grounded && can_act && l1, self.clips.left_shot) {
                // A crossbow in the left hand: L1 shoots ("from the hip").
                if let Some(t) = self.lock_on {
                    self.facing = (t[0] - self.body.pos[0]).atan2(t[2] - self.body.pos[2]);
                }
                if self.start(Action::Attack(LEFT_SHOT), Some(clip), 0.1) {
                    self.attack_active = false;
                    self.judge = None;
                    self.stamina -= self.attack_cost;
                    crate::logln!("hero: left-hand shot");
                }
            } else if grounded && c.heavy && can_act && !self.clips.heavy.is_empty() {
                self.attack(wish, mag, true);
            } else if grounded && c.attack && can_act && !self.clips.attacks.is_empty() {
                self.attack(wish, mag, false);
            } else if grounded && c.parry && can_act && self.guard.is_some_and(|g| g.parry) && self.start(Action::Parry, self.clips.parry, 0.08) {
                if let Some(t) = self.lock_on {
                    self.facing = (t[0] - self.body.pos[0]).atan2(t[2] - self.body.pos[2]);
                }
                self.stamina -= PARRY_COST;
            } else {
                let mut speed = 0.0;
                // Wading (water, swamp): MoveParam 1005's heavy walk, no run or sprint.
                let slowed = self.effects.move_type() == SLOWED;
                let a = if !grounded && self.air > 0.3 {
                    Action::Fall
                } else if let (Some(t), false) = (self.lock_on, c.sprint && mag > 0.15) {
                    // Locked on: face the target and strafe with the directional clips.
                    let to = (t[0] - self.body.pos[0]).atan2(t[2] - self.body.pos[2]);
                    let diff = wrap_angle(to - self.facing);
                    self.facing = wrap_angle(self.facing + diff.clamp(-TURN_RATE * dt, TURN_RATE * dt));
                    if mag > 0.15 {
                        let (s, co) = self.facing.sin_cos();
                        let n = [wish[0] / mag.max(1e-4), wish[1] / mag.max(1e-4)];
                        let local = [n[0] * co - n[1] * s, n[0] * s + n[1] * co];
                        let run = !(c.walk || mag < 0.6 || slowed);
                        let set = if run && !self.clips.strafe_run.is_empty() { &self.clips.strafe_run } else { &self.clips.strafe_walk };
                        let k = if run { 1 } else { 0 };
                        let v = if slowed { self.clips.slow_speed.min(self.clips.speed[0]) * mag.clamp(0.5, 1.0) } else { self.clips.speed[k] * if k == 0 { mag.max(0.5) } else { 1.0 } };
                        d = [n[0] * v * dt, n[1] * v * dt];
                        speed = v;
                        let a = if run { Action::Run } else { Action::Walk };
                        if let Some(clip) = best_dir(set, local).or(self.loop_for(a)) {
                            if self.action != a || self.anim.clip != clip {
                                self.anim.play(clip, true, 0.2);
                            }
                        }
                        self.action = a;
                        a
                    } else {
                        Action::Idle
                    }
                } else if mag > 0.15 {
                    let target = wish[0].atan2(wish[1]);
                    let diff = wrap_angle(target - self.facing);
                    self.facing = wrap_angle(self.facing + diff.clamp(-TURN_RATE * dt, TURN_RATE * dt));
                    let (k, a) = if slowed {
                        (0, Action::Walk)
                    } else if c.sprint && self.stamina > 0.0 && !self.guarding {
                        (2, Action::Sprint)
                    } else if c.walk || mag < 0.6 {
                        (0, Action::Walk)
                    } else {
                        (1, Action::Run)
                    };
                    let v = if slowed && self.clips.slow_walk.is_some() { self.clips.slow_speed * mag.clamp(0.5, 1.0) } else { self.clips.speed[k] * if k == 0 { mag.max(0.5) } else { 1.0 } };
                    d = [self.facing.sin() * v * dt, self.facing.cos() * v * dt];
                    speed = v;
                    a
                } else {
                    Action::Idle
                };
                // The walk changes with the ground: the heavy wade in water, the normal one out.
                let walk = if slowed && a == Action::Walk && self.lock_on.is_none() { self.clips.slow_walk.or(self.loop_for(a)) } else { self.loop_for(a) };
                if a != self.action {
                    self.start(a, walk, 0.2);
                    self.action = a;
                } else if a == Action::Walk && self.lock_on.is_none() && walk.is_some_and(|w| w != self.anim.clip) {
                    if let Some(w) = walk {
                        self.anim.play(w, true, 0.2);
                    }
                }
                // Past the height that kills, the fall turns into DS1's flail.
                if a == Action::Fall && self.lethal_drop() {
                    if let Some(f) = self.clips.fall_death.filter(|&f| self.anim.clip != f) {
                        crate::logln!("hero: a fatal fall");
                        self.anim.play(f, true, 0.2);
                    }
                }
                // Play the locomotion loop at the speed the body actually moves, so feet
                // don't slide (slow stick walking).
                if speed > 0.0 {
                    let cs = clips.get(self.anim.clip).and_then(clip_speed);
                    self.anim.rate = cs.map_or(1.0, |s| (speed / s).clamp(0.3, 2.0));
                }
            }
        }
        self.stamina = self.stamina.max(0.0);
        // Shield up while standing/walking/running (not sprinting) or absorbing a hit.
        self.guarding = c.guard && self.guard.is_some() && !self.dead() && self.body.grounded && matches!(self.action, Action::Idle | Action::Walk | Action::Run | Action::GuardHit);
        let goal = if self.guarding && self.action != Action::GuardHit { 1.0 } else { 0.0 };
        self.guard_w += (goal - self.guard_w).clamp(-8.0 * dt, 8.0 * dt);
        self.body.move_by(d, jump, dt, col);
        self.air = if self.body.grounded { 0.0 } else { self.air + dt };
        if let Some(drop) = self.body.take_landing() {
            let dmg = crate::player::fall_damage(drop, self.max_hp);
            if let (Action::Plunge(0 | 1), Some(p), false) = (self.action, self.clips.plunge, self.dead()) {
                // The impact: a new swing (whatever the blade lands on is hit once more).
                if dmg >= self.hp && dmg > 0.0 {
                    self.take(dmg);
                } else {
                    self.hp -= dmg;
                    self.judge = None;
                    self.start(Action::Plunge(2), Some(p[2]), 0.03);
                    crate::logln!("hero: plunge lands after {drop:.1} m");
                }
            } else if dmg > 0.0 && !self.dead() {
                crate::logln!("hero: fell {drop:.1} m, {dmg:.0} damage");
                if dmg >= self.hp {
                    self.take(dmg);
                    // DS1's fall death: the impact (a00_6067), not the standing death.
                    if self.dead() {
                        self.start(Action::Death, self.clips.fall_dead.or(self.clips.death), 0.05);
                    }
                } else {
                    // DS1 plays the heavy landing (a00_1760), not a hit stagger.
                    self.hp -= dmg;
                    if !self.start(Action::Land, self.clips.land_heavy.or(self.clips.land), 0.05) {
                        self.take(0.0);
                    }
                }
            } else if self.action == Action::Fall && !self.dead() {
                // Unhurt: the light landing, the medium one from half the safe height on.
                let clip = if drop >= LAND_MID_DROP { self.clips.land_mid.or(self.clips.land) } else { self.clips.land };
                self.start(Action::Land, clip, 0.05);
            }
        } else if self.air > ABYSS_SECS && !self.dead() {
            crate::logln!("hero: fell into the abyss");
            // Even in god mode, or the hero would fall for ever.
            let god = std::mem::replace(&mut self.god, false);
            self.take(self.hp);
            self.god = god;
            // Still falling: the flail goes on under YOU DIED.
            if let Some(f) = self.clips.fall_death {
                self.anim.play(f, true, 0.1);
            }
        }
    }
}

/// Where DS1's running jump (a00_0900) lands: its landing sounds (TAE 128 [8, 2001] and
/// [8, 3001]) and the step at 0.60-0.67 s, as its landing windows start (0.63 s). Our impulse
/// and gravity come down after 0.59 s on flat ground.
pub const JUMP_LANDS: f32 = 0.63;

/// From this drop (m) an unhurt landing is the medium one (1755), below it the light one (1750).
/// [?] DS1's own threshold is unknown: half the height that starts to hurt.
pub const LAND_MID_DROP: f32 = crate::player::FALL_SAFE * 0.5;

/// Ladder rung height (m) and climbing speed (m/s) of the rung clips.
const RUNG: f32 = 0.5;
const CLIMB_SPEED: f32 = 1.25;
/// Sliding down a ladder (7001: 0.5 m per 0.1 s).
const SLIDE_SPEED: f32 = 5.0;

/// `Action::Attack(n)`: from this index on, n is a heavy (R2) swing.
pub const HEAVY: u8 = 16;
/// `Action::Attack(n)` for the special swings (no chain follows them).
pub const KICK: u8 = 32;
pub const JUMP_ATTACK: u8 = 33;
pub const RUN_ATTACK: u8 = 34;
pub const ROLL_ATTACK: u8 = 35;
/// [`Action::Attack`] of a crossbow in the left hand (L1: its a46_5000).
pub const LEFT_SHOT: u8 = 36;
/// TAE event: a bullet leaves ([dummy, _, judge, _]): an enemy's arrow or spell, the hero's
/// bow and crossbow shots (judge 300; 400 from the left hand).
pub const SHOT_EVENT: u32 = 2;
/// "Forward and attack together": the stick pushed from neutral at most this long before.
const PUSH_WINDOW: f32 = 0.15;
/// Heavy attack stamina when its BehaviorParam_PC row is unknown (DS1's R2 costs about 1.5x).
pub const HEAVY_COST_FACTOR: f32 = 1.5;

/// Seconds of free fall without finding ground before the hero is considered lost.
const ABYSS_SECS: f32 = 4.0;

/// Behaviour state of an NPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiState {
    Idle,
    Chase,
    Attack,
    Stagger,
    Return,
    Dead,
    /// Victim of a backstab/riposte: the throw clip plays out without AI.
    Thrown,
}

/// Chase give-up radius and max height difference (metres). Aggro and leash come from
/// `Stats` (NpcThinkParam); these two constants are fallbacks.
pub const AGGRO_DIST: f32 = 12.0;
pub const LOSE_DIST: f32 = 20.0;
pub const LEASH_DIST: f32 = 30.0;
const AGGRO_DY: f32 = 4.0;
/// Reach of an attack without root motion (arm + weapon).
const MELEE_REACH: f32 = 1.5;
/// Facing error (radians) above which NPCs turn on the spot instead of walking.
const TURN_IN_PLACE: f32 = 1.0;
/// A summoned phantom's look: see-through and pale (the dying fade's whitening at this
/// opacity; DS1's white phantoms glow, part 3 at 1:27:20).
/// Every animation id the game's 18 scripts play on characters (EMEVD ForceAnimationPlayback,
/// SetSpecialAnimationS) outside the AI's act ranges. From a scan of the game's data: 221 of the 339 uses
/// were missing, and the clip was "not found".
/// - 7000-7019: perches, swoops and boss intros. The second Bell Gargoyle waits as 7000 on the
///   bell tower, 21 m up, and 7001's root motion brings it down to the roof.
/// - 8000-8010 and 8100: tail cuts and part breaks.
/// - The rest: idles 0-3, 100-101, 200, 500, 603, damage 2000-2007, 6082-6084, 6200, 6951,
///   7151, the fog walk 7410, 7821-7917, 8289, 8300.
/// - Five-digit ids name their set: 13000 is a01_3000.
pub const EVENT_ANIMS: [std::ops::Range<u32>; 22] = [
    0..4,
    100..102,
    200..201,
    500..501,
    603..604,
    2000..2008,
    6082..6085,
    6200..6201,
    6951..6952,
    7000..7020,
    7151..7152,
    7410..7411,
    7821..7918,
    8000..8011,
    8100..8101,
    8289..8290,
    8300..8301,
    10000..10001,
    13000..13001,
    13005..13006,
    17006..17007,
    29060..29061,
];

pub const PHANTOM_OPACITY: f32 = 0.55;
/// A summoned phantom's pallor ([`Npc::look`]) and a fully faded dying NPC's.
pub const PHANTOM_WHITE: f32 = 0.8;
pub const ASH_WHITE: f32 = 0.85;
/// A phantom following the hero starts walking beyond this distance (m), stops within
/// [`ALLY_FOLLOW_STOP`], and runs beyond [`ALLY_RUN_DIST`].
const ALLY_FOLLOW_START: f32 = 4.0;
const ALLY_FOLLOW_STOP: f32 = 2.0;
const ALLY_RUN_DIST: f32 = 7.0;
/// Walking through a fog gate (EMEVD animation 7410 on an NPC): metres per second.
const NPC_FOG_WALK_SPEED: f32 = 1.8;
/// Seconds between line-of-sight raycasts.
const SIGHT_INTERVAL: f32 = 0.25;
/// Seconds a corpse stays visible.
/// How see-through a dying NPC is `t` seconds into its death clip: the TAE's opacity keys
/// (event 193: from arg0 to arg1 over the event's span). Silver Knights and bosses fade out
/// as their white wisps rise; hollows have no keys and their bodies stay.
pub fn death_opacity(chr: &Character, clip: usize, t: f32) -> f32 {
    let Some(ev) = chr.anims.clip_names.get(clip).and_then(|n| chr.anims.events(n)) else { return 1.0 };
    let mut keys: Vec<(f32, f32, f32, f32)> = ev.events.iter().filter(|e| e.kind == 193).map(|e| (e.start, e.end, f32::from_bits(e.arg_i32(0) as u32), f32::from_bits(e.arg_i32(1) as u32))).collect();
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut o = 1.0;
    for (s, e, a, b) in keys {
        if t < s {
            break;
        }
        o = if t >= e { b } else { a + (b - a) * (t - s) / (e - s).max(1e-3) };
    }
    o.clamp(0.0, 1.0)
}

/// NPC clips. Attacks carry their reach (base reach + share of forward root motion).
#[derive(Debug, Clone, Default)]
pub struct NpcClips {
    pub idle: Option<usize>,
    pub walk: Option<usize>,
    pub run: Option<usize>,
    pub hit: Option<usize>,
    pub death: Option<usize>,
    pub attacks: Vec<(usize, f32)>,
    /// Walk and run speeds (m/s).
    pub speed: [f32; 2],
    /// Parry stun (opens the riposte window, TAE JumpTable 24) and the throw victim clips
    /// (ThrowParam defAnimId: 2500 backstab, 2510 riposte for every enemy).
    pub parried: Option<usize>,
    pub backstabbed: Option<usize>,
    pub riposted: Option<usize>,
}

impl NpcClips {
    /// Enemy ids (c2500 survey): 0000 idle, 0200 walk, 0500 run, 2000 hit, 2100 death,
    /// 3000..3019 attacks (only those with a TAE attack window are used).
    pub fn resolve(chr: &mut Character, groups: &[u32]) -> NpcClips {
        let a = &mut chr.anims;
        let mut c = NpcClips {
            idle: a.find(groups, 0),
            walk: a.find(groups, 200),
            run: a.find(groups, 500),
            hit: a.find(groups, 2000).or_else(|| a.find(groups, 2001)),
            // 2200..2209 are the deaths (with the fade and ragdoll events); 2100 is not one.
            death: a.find(groups, 2200).or_else(|| a.find(groups, 2100)),
            attacks: Vec::new(),
            speed: [1.0, 3.0],
            parried: a.find(groups, 2040).or_else(|| a.find(groups, 2020)),
            backstabbed: a.find(groups, 2500),
            riposted: a.find(groups, 2510),
        };
        for id in 3000..3020 {
            let Some(i) = a.find(groups, id) else { continue };
            let windowed = a.events(&a.clip_names[i]).is_some_and(|e| e.events.iter().any(|ev| ev.kind == 1));
            if windowed {
                let clip = &a.clips[i];
                let fwd = (-clip.root_at(clip.duration)[2]).max(0.0);
                c.attacks.push((i, MELEE_REACH + 0.6 * fwd));
            }
        }
        for (k, clip) in [c.walk, c.run].into_iter().enumerate() {
            if let Some(s) = clip.and_then(|i| clip_speed(&a.clips[i])) {
                c.speed[k] = s;
            }
        }
        c
    }
}

/// An animated NPC/enemy instance.
#[derive(Debug, Clone)]
pub struct Npc {
    pub chr: usize,
    pub name: String,
    pub pos: [f32; 3],
    /// Facing direction (sin, cos) like the hero.
    pub facing: f32,
    pub anim: anim::Player,
    pub animated: bool,
    pub home: [f32; 3],
    home_facing: f32,
    pub stats: Stats,
    hostile0: bool,
    pub state: AiState,
    pub clips: NpcClips,
    cooldown: f32,
    next_attack: usize,
    /// Judge id of the open attack window.
    pub judge: Option<i32>,
    /// Attack windows opened so far (identifies the current swing).
    pub swings: u32,
    /// Last hero swing that damaged this NPC / last own swing that damaged the hero.
    pub hit_by: u32,
    pub hit_target: u32,
    pub dead_time: f32,
    /// Shared navmesh for pathfinding (None: walk straight at the goal).
    pub nav: Option<std::sync::Arc<crate::nav::NavMesh>>,
    route: Vec<[f32; 3]>,
    route_age: f32,
    seen: bool,
    sense_age: f32,
    /// EMEVD entity id (-1 none).
    pub entity: i32,
    /// Event-controlled: disabled NPCs are hidden and inert; with i off they stand still.
    pub enabled: bool,
    pub ai: bool,
    /// Event immortality: HP never drops below 1.
    pub immortal: bool,
    /// A summoned phantom on the hero's side (`mapevent::SummonSign`): it fights the nearest
    /// enemy (its `update` target) and follows the hero otherwise (`home` is the hero); the
    /// hero's swings pass through it, enemies fight it.
    pub ally: bool,
    /// A phantom on its way home (boss dead, hero dead): fades out, then is disabled.
    pub leaving: bool,
    /// Metres left of a walk through a fog gate (scripted animation 7410).
    pub fog_walk: f32,
    /// Lua battle brain (None: built-in chase/attack picker) and its command this frame.
    pub brain: Option<crate::aigoal::Brain>,
    pub cmd: Option<crate::aigoal::AiCmd>,
    /// Action clips by EzState/animation id (attacks 3000+, 700+, steps 6000+).
    pub act_clips: Vec<(i32, usize)>,
    /// Script animations by id ([`EVENT_ANIMS`]: perches, swoops, intros, part breaks), looked
    /// up before the acts. Kept apart so the AI's act ids (a human NPC's NPC_ATK 0..29) don't
    /// shadow them.
    pub event_clips: Vec<(i32, usize)>,
    /// Actions started, last requested action unavailable, hurt since the brain's last tick.
    pub acts: u32,
    pub act_missing: bool,
    pub damaged: bool,
    /// EMEVD SetCharacterInvincibility: takes no damage at all.
    pub invincible: bool,
    /// EMEVD RequestCharacterAiCommand: command id per slot, read by the Lua brain.
    pub ai_requests: [i32; 4],
    /// Playing an EMEVD-forced animation (full 3D root motion, no AI, no flinch).
    pub forced: bool,
    /// The idle clip before any SetSpecialAnimationS waiting animation.
    idle0: Option<usize>,
    /// SetSpecialAnimationS cancel animation: played (with its root motion) when the NPC
    /// leaves its waiting pose. New Londo's ambushers hang 2.2 m under a ledge (pose 9000) and
    /// climb up with 9060.
    pub cancel_anim: Option<i32>,
    /// Active SpEffects and status gauges (resistances from NpcParam).
    pub effects: crate::speffect::Effects,
    /// Clip sets per animation id offset (SpEffect animIdOffset: the mimic's closed chest uses
    /// a01_, +10000), the offset in use, and SpEffects its TAE applied this frame (event 66).
    clip_sets: Vec<(i64, NpcClips, Vec<(i32, usize)>, Vec<(i32, usize)>)>,
    pub anim_offset: i64,
    pub tae_effects: Vec<i64>,
    /// Bullets its clips fired this frame (TAE 2: the dummy poly it leaves from, the behaviour
    /// judge): the Titanite Demon's lightning, the drake's fire, archers' arrows.
    pub shots: Vec<(i16, i32)>,
    /// Sounds its animations played this frame (TAE 128/129: sound type, id).
    pub sounds: Vec<(i32, i32)>,
    /// NpcParam's always-on effects, back after a reset (a woken mimic is a chest again).
    resident: Vec<crate::speffect::Def>,
    /// 1 opaque .. 0 gone: a dead NPC fading out ([`death_opacity`]).
    pub opacity: f32,
    /// The map's start pose (MSB InitAnimID: a hollow crouching or sitting against a wall,
    /// Oscar slumped), looped as the idle until the NPC first engages; `posed` while it holds.
    pub start_pose: Option<usize>,
    pub posed: bool,
    /// EMEVD SetCharacterGravity / SetCharacterMapHits: off for the Burg's drake perched on
    /// its tower (no snapping down to the ground, no sliding along walls).
    pub gravity: bool,
    pub map_hits: bool,
    /// Dummy polys the map scripts ask about (the mimic's lid, 7, for its "Open" button) and
    /// their world positions, refreshed with the skin each frame.
    pub dummy_req: Vec<i16>,
    pub dummy_pos: Vec<(i16, [f32; 3])>,
    /// The always-on effects' HP rate, already in `stats.max_hp`.
    hp_scale: f32,
    /// The always-on effects' defence rates (physical, magic, fire, lightning): see
    /// [`Npc::defences`].
    pub def_scale: [f32; 4],
    /// Unloaded by EMEVD SetCharacterBackreadState (Firelink's NPCs for the 3 s after the
    /// crow drops you); only these come back with it.
    pub unloaded: bool,
    /// EMEVD SetCharacterAnimationState off: held still in its pose (the Painted World's
    /// hanging bodies until released).
    pub frozen: bool,
    /// A human (c0000) NPC's kit ([`Human`]): its swings rate like the hero's
    /// ([`crate::combat::pc_attack`]), its spells cast like his.
    pub human: Option<Human>,
    /// Who a summoned phantom follows (the hero), in place of its home.
    pub lead: Option<[f32; 3]>,
    /// Display masks: bit n shows the model's `#nn#` materials (NpcParam modelDispMask, then
    /// EMEVD ChangeCharacterDispMask: a cut tail is hidden).
    pub disp_mask: u64,
    /// Breakable parts (EMEVD CreateNpcPart: the Bell Gargoyle's and the drake's tails).
    pub parts: Vec<NpcPart>,
    /// TAE event messages (type 231) its current clip has passed (EMEVD
    /// IfCharacterHasEventMessage: the drake's tail falls at message 400 of its 8000/8010).
    pub messages: Vec<i32>,
    /// World positions of its tail bones while it has a tail part to hit (root first).
    pub tail: Vec<[f32; 3]>,
    /// A hit's push still to slide out (velocity, m/s, XZ), how long it holds full speed (s)
    /// and how fast it then dies away (m/s²): see [`Npc::knock_back`].
    pub knocked: [f32; 2],
    knock_hold: f32,
    knock_slow: f32,
}

/// An NPC's breakable part (EMEVD CreateNpcPart). Group 1 is its tail here (the gargoyle,
/// the drake): hits near its tail bones ([`crate::combat::hits_tail`]) wear it down.
#[derive(Debug, Clone, PartialEq)]
pub struct NpcPart {
    pub id: i64,
    pub group: i64,
    pub hp: f32,
    pub max_hp: f32,
    /// Damage to the part per damage dealt (damageCorrection), and to the body for a hit on
    /// the part alone (bodyDamageCompensation).
    pub damage_rate: f32,
    pub body_rate: f32,
}

/// How a character is drawn: opacity, pallor (0 its colours .. 1 ash white) and display
/// masks (bit n shows the `#nn#` materials).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub alpha: f32,
    pub ash: f32,
    pub mask: u64,
}

impl Default for Look {
    fn default() -> Look {
        Look { alpha: 1.0, ash: 0.0, mask: u64::MAX }
    }
}

/// A human NPC's kit, from its CharaInitParam row ([`human_kit`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Human {
    /// The right hand's weapons (`equip_Wep_Right`, `equip_Subwep_Right`, with their upgrade;
    /// -1 none) and the slot in hand (ai_define.lua WEP_Primary 0, WEP_Secondary 1).
    pub right: [i64; 2],
    pub slot: usize,
    /// The left hand's weapon.
    pub left: i64,
    /// [`ai_weapon_category`] of the right weapons and the left one (set by [`Npc::make_human`]).
    pub right_cate: [i32; 2],
    pub left_cate: i32,
    /// Attributes, as [`crate::progress::ATTR_FIELDS`].
    pub attrs: [i64; 8],
    /// Its spells (`equip_Spell_01..07`): MagicParam ids.
    pub spells: Vec<i64>,
    /// Its covenant (`vowType`, numbered as the scripts' IfPlayersCovenant): [`SUNLIGHT_VOW`] on
    /// Solaire's five summons (6540-6544), 4 on the red-sign phantoms, 0 or 1 on the rest.
    pub vow: i64,
    /// The right weapons' part stems (`wp_a_xxxx`, [`crate::character::Loadout::weapon_right_alt`]):
    /// the one not in hand is hidden ([`Npc::hide_parts`]).
    pub parts: [Option<String>; 2],
    /// Its cast clip reached [`CAST_EVENT`] this frame: the spell leaves its hand.
    pub cast_fired: bool,
}

impl Human {
    /// The right weapon in hand.
    pub fn weapon(&self) -> i64 {
        self.right[self.slot]
    }
}

/// ai_define.lua's weapon categories (`ai:GetWepCateRight()`: WEP_CATE_None 0, Shield 1,
/// Bow 2, Crossbow 3, Wand 4) from EquipParamWeapon `weaponCategory`: 8 catalysts, talismans
/// and flames (all three cast), 10 bows, 11 crossbows, 12 shields.
pub fn ai_weapon_category(gp: &crate::gameparam::GameParams, weapon: i64) -> i32 {
    let cat = gp.resolve("EquipParamWeapon", weapon).and_then(|w| gp.int("EquipParamWeapon", w, "weaponCategory"));
    match cat {
        Some(8) => 4,
        Some(10) => 2,
        Some(11) => 3,
        Some(12) => 1,
        _ => 0,
    }
}

/// The Warrior of Sunlight covenant (CharaInitParam `vowType`): a gold phantom.
pub const SUNLIGHT_VOW: i64 = 3;
/// EquipParamGoods row of the Sunlight Medal.
pub const SUNLIGHT_MEDAL: i64 = 375;

/// A human NPC's kit from CharaInitParam row `init`.
pub fn human_kit(gp: &crate::gameparam::GameParams, init: i64) -> Human {
    const INIT: &str = "CharaInitParam";
    let row = gp.resolve(INIT, init);
    let field = |f: &str| row.and_then(|r| gp.int(INIT, r, f));
    let right = field("equip_Wep_Right").filter(|&w| w >= 0).unwrap_or(crate::equip::BARE[crate::equip::RIGHT]);
    let right2 = field("equip_Subwep_Right").filter(|&w| w > 0).unwrap_or(-1);
    Human {
        right: [right, right2],
        left: field("equip_Wep_Left").unwrap_or(-1),
        attrs: crate::progress::ATTR_FIELDS.map(|f| field(f).unwrap_or(10)),
        spells: (1..=7).filter_map(|k| field(&format!("equip_Spell_0{k}")).filter(|&m| m > 0)).collect(),
        vow: field("vowType").unwrap_or(0),
        ..Human::default()
    }
}

/// ai_define.lua's moves that change what the hands hold: NPC_ATK_SwitchWep 8 (two hands),
/// NPC_ATK_ChangeWep_R1 13, _R2 14, _L1 15, _L2 16. They play no clip here [?] (the hero's own
/// swap, `World::cycle_weapon`, is instant too).
pub const NPC_ATK_WEAPON_MOVES: [i32; 5] = [8, 13, 14, 15, 16];
/// ai_define.lua NPC_ATK_MagicR 21 and NPC_ATK_MagicL (= NPC_ATK_Magic) 6: the first spell's
/// cast clip ([`CAST_CLIPS`] + its MagicParam `refType`).
pub const NPC_ATK_MAGIC: [(i32, usize); 2] = [(21, 0), (6, 1)];

/// The human NPCs' battle moves (ai_define.lua NPC_ATK_*), played with the player's motions
/// for their weapon, as the hero's buttons are: R1 (the light chain's first swing), R2, the
/// kick, the shield's parry, the four rolls and the backstep. Guard, magic, items, weapon
/// switches and ladders have no motion here yet (the brain moves on).
pub const NPC_ATK_MOTIONS: [(i32, u32); 10] = [(0, 3000), (1, 3300), (2, 3100), (5, 5100), (9, 710), (10, 711), (11, 712), (12, 713), (17, 710), (18, 760)];

impl Npc {
    /// Makes this a human NPC with `kit` ([`human_kit`]): its weapon and attributes rate its swings, and the battle
    /// scripts' NPC_ATK moves ([`NPC_ATK_MOTIONS`]) play its weapon's player motions (`groups`;
    /// the parry from the left hand's, `left`). Rolls use the mid-weight set where the model
    /// has it (most NPCs' equip load), else the light one.
    /// Its spells ([`NPC_ATK_MAGIC`]) cast with the hero's cast clips for their `refType`
    /// (`gp`).
    pub fn make_human(&mut self, chr: &mut Character, groups: &[u32], kit: Human, gp: &crate::gameparam::GameParams) {
        const W: &str = "EquipParamWeapon";
        let wf = |w: i64, f: &str| gp.resolve(W, w).and_then(|r| gp.int(W, r, f));
        let left = wf(kit.left, "wepmotionCategory").filter(|&m| m > 0).map(|m| m as u32);
        let lg: Vec<u32> = left.into_iter().chain([0]).collect();
        let mut acts = Vec::new();
        for (act, id) in NPC_ATK_MOTIONS {
            let found = match id {
                5100 => chr.anims.find(&lg, id),
                710..=713 => chr.anims.find(groups, id).or_else(|| chr.anims.find(groups, id - 10)),
                _ => chr.anims.find(groups, id),
            };
            if let Some(c) = found {
                acts.push((act, c));
            }
        }
        let mut kit = kit;
        kit.right_cate = kit.right.map(|w| ai_weapon_category(gp, w));
        kit.left_cate = ai_weapon_category(gp, kit.left);
        // The right weapons' meshes on its right hand (`wp_a_<equipModelId>`).
        let on_right = |p: &&crate::character::Part| p.attach.is_some_and(|b| chr.skeleton.bones.get(b).is_some_and(|n| n == "R_Weapon"));
        kit.parts = kit.right.map(|w| {
            let m = wf(w, "equipModelId").filter(|_| w > 0)?;
            chr.parts.iter().filter(on_right).find(|p| p.name.ends_with(&format!("_{m:04}"))).map(|p| p.name.clone())
        });
        if let Some(&spell) = kit.spells.first() {
            let t = gp.resolve("Magic", spell).and_then(|r| gp.int("Magic", r, "refType")).unwrap_or(0).clamp(0, 29) as u32;
            for (act, hand) in NPC_ATK_MAGIC {
                if let Some(c) = chr.anims.find(groups, CAST_CLIPS[hand] + t).or_else(|| chr.anims.find(groups, CAST_CLIPS[hand])) {
                    acts.push((act, c));
                }
            }
        }
        self.human = Some(kit);
        crate::logln!("{}: human moves {:?}", self.name, acts.iter().map(|a| a.0).collect::<Vec<_>>());
        for set in &mut self.clip_sets {
            set.2.retain(|a| a.0 >= 100);
            set.2.extend(acts.iter().copied());
        }
        self.act_clips.retain(|a| a.0 >= 100);
        self.act_clips.extend(acts);
    }

    /// Places an NPC at its MSB position playing idle from a per-instance phase offset.
    /// MSB yaw rotates model space directly, i.e. facing = yaw - pi.
    pub fn new(chr_index: usize, chr: &mut Character, name: &str, pos: [f32; 3], yaw: f32, phase: f32, stats: Stats, groups: &[u32]) -> Npc {
        // AI acts plus event animations (EMEVD ForceAnimationPlayback / SetSpecialAnimationS).
        let acts = |chr: &mut Character, groups: &[u32]| -> Vec<(i32, usize)> {
            (3000..3040).chain(700..730).chain(6000..6004).chain(1500..1510).chain(1750..1760).chain(9000..9100).filter_map(|id| chr.anims.find(groups, id).map(|c| (id as i32, c))).collect()
        };
        // Script animations: five-digit ids name their own set (13000 = a01_3000).
        let events = |chr: &mut Character, groups: &[u32]| -> Vec<(i32, usize)> {
            let find = |chr: &mut Character, id: u32| if id >= 10000 { chr.anims.find(&[id / 10000], id % 10000) } else { chr.anims.find(groups, id) };
            EVENT_ANIMS.iter().flat_map(|r| r.clone()).filter_map(|id| find(chr, id).map(|c| (id as i32, c))).collect()
        };
        let clips = NpcClips::resolve(chr, groups);
        let act_clips = acts(chr, groups);
        let event_clips = events(chr, groups);
        // The other animation sets an effect can switch to (a01_..a03_), falling back to the
        // base ones where a set has no clip of its own.
        let mut clip_sets = vec![(0, clips.clone(), act_clips.clone(), event_clips.clone())];
        for g in 1..4u32 {
            if chr.anims.find(&[g], 0).is_some() && !groups.contains(&g) {
                let gs: Vec<u32> = std::iter::once(g).chain(groups.iter().copied()).collect();
                clip_sets.push((g as i64 * 10000, NpcClips::resolve(chr, &gs), acts(chr, &gs), events(chr, &gs)));
            }
        }
        let mut anim = anim::Player::default();
        let idle0 = clips.idle;
        let stats_mask = stats.disp_mask.unwrap_or(u64::MAX);
        if let Some(i) = clips.idle {
            anim.play(i, true, 0.0);
            anim.advance(phase, &chr.anims.clips);
        }
        let facing = wrap_angle(yaw - MODEL_YAW_OFFSET);
        let effects = crate::speffect::Effects::with_resist(stats.resist);
        Npc {
            chr: chr_index,
            name: name.to_string(),
            pos,
            facing,
            anim,
            animated: clips.idle.is_some(),
            home: pos,
            home_facing: facing,
            hostile0: stats.hostile,
            stats,
            state: AiState::Idle,
            clips,
            cooldown: 0.0,
            next_attack: 0,
            judge: None,
            swings: 0,
            hit_by: 0,
            hit_target: 0,
            dead_time: 0.0,
            nav: None,
            route: Vec::new(),
            route_age: f32::MAX,
            seen: false,
            sense_age: SIGHT_INTERVAL,
            entity: -1,
            enabled: true,
            ai: true,
            immortal: false,
            ally: false,
            leaving: false,
            fog_walk: 0.0,
            brain: None,
            cmd: None,
            act_clips,
            event_clips,
            acts: 0,
            act_missing: false,
            damaged: false,
            invincible: false,
            ai_requests: [0; 4],
            forced: false,
            idle0,
            cancel_anim: None,
            effects,
            clip_sets,
            anim_offset: 0,
            tae_effects: Vec::new(),
            shots: Vec::new(),
            sounds: Vec::new(),
            resident: Vec::new(),
            opacity: 1.0,
            start_pose: None,
            posed: false,
            gravity: true,
            map_hits: true,
            dummy_req: Vec::new(),
            dummy_pos: Vec::new(),
            hp_scale: 1.0,
            def_scale: [1.0; 4],
            unloaded: false,
            frozen: false,
            human: None,
            lead: None,
            disp_mask: stats_mask,
            parts: Vec::new(),
            messages: Vec::new(),
            tail: Vec::new(),
            knocked: [0.0; 2],
            knock_hold: 0.0,
            knock_slow: 0.0,
        }
    }

    /// Pushed `dist` metres along `dir` (XZ) by a hit (AtkParam knockbackDist), less its
    /// [`crate::combat::Stats::knockback_resist`], timed by `time` (the hit's
    /// [`crate::combat::Attack::knock_time`]); slides along the ground as its walk does
    /// (stopping at ledges). Not while dead, thrown, in a scripted clip, walking a fog gate,
    /// or off the ground (perched or flying).
    pub fn knock_back(&mut self, dir: [f32; 2], dist: f32, time: (f32, f32)) {
        let dist = dist * (1.0 - self.stats.knockback_resist / 100.0);
        if self.dead() || self.forced || self.fog_walk > 0.0 || self.state == AiState::Thrown || !self.gravity || !self.map_hits {
            return;
        }
        if let Some((v, slow)) = crate::player::knock_velocity(dir, dist, time) {
            self.knocked = v;
            self.knock_hold = time.0.max(0.0);
            self.knock_slow = slow;
            crate::logln!("{}: knocked {dist:.2} m", self.name);
        }
    }

    /// EMEVD ChangeCharacterTeamTypeAndForceExitSpecialAnimations: out of its start pose and
    /// event waiting animation, back to the normal idle.
    pub fn leave_pose(&mut self) {
        self.posed = false;
        self.set_waiting_anim(-1);
    }

    /// Holds the map's start pose `clip` (looped) until the NPC engages; again after a reset.
    pub fn set_start_pose(&mut self, clip: usize) {
        self.start_pose = Some(clip);
        self.posed = true;
        self.clips.idle = Some(clip);
        self.anim.play(clip, true, 0.0);
    }

    /// Physical and elemental defences with the area scaling applied (the corridor hollows
    /// of the Asylum: 77 x 2.06).
    pub fn defences(&self) -> (f32, [f32; 3]) {
        let s = self.def_scale;
        (self.stats.def_phys * s[0], std::array::from_fn(|k| self.stats.def_elem[k] * s[k + 1]))
    }

    /// Puts on NpcParam's always-on effects (`Stats::resident`) and the animation set they
    /// choose. Slot 4 is DS1's per-area scaling (7000-7015): its HP rate is part of the
    /// enemy's max HP (Silver Knight 221 x 2.1 = 464, Capra Demon 980 x 1.2 = 1176, as the
    /// wikis list for a first playthrough); its attack rate applies with the other effects.
    pub fn apply_resident(&mut self, gp: &crate::gameparam::GameParams) {
        self.resident = self.stats.resident.iter().filter_map(|&id| crate::speffect::Def::load(gp, id)).collect();
        self.effects.set_resident(&self.resident);
        self.def_scale = std::array::from_fn(|k| self.resident.iter().map(|d| d.def_rate[k]).filter(|&r| r > 0.0).product());
        let scale: f32 = self.resident.iter().map(|d| d.max_hp_rate).product();
        if scale > 0.0 && scale != self.hp_scale {
            self.stats.max_hp = (self.stats.max_hp / self.hp_scale * scale).round();
            self.hp_scale = scale;
        }
        self.stats.hp = self.spawn_hp();
        self.sync_anim_offset();
    }

    /// The HP an NPC starts with: full, less the one-time HP change of its always-on effects,
    /// applied as they are put on.
    /// - Only one enemy has such a cut: the second Bell Gargoyle. Its 5490 (changeHpRate 52)
    ///   brings it in with 480 of its 1000, as the wikis list.
    /// - NPCs 6300/6301 carry a full heal (5450), which changes nothing.
    fn spawn_hp(&self) -> f32 {
        let once: f32 = self.resident.iter().filter(|d| d.interval <= 0.0).map(|d| d.hp_point + d.hp_rate / 100.0 * self.stats.max_hp).sum();
        (self.stats.max_hp - once).clamp(1.0, self.stats.max_hp).round()
    }

    /// Follows the animation id offset of the active effects: swaps to that clip set (the
    /// mimic's chest form and back), idling in the new set's idle.
    pub fn sync_anim_offset(&mut self) {
        let off = self.effects.anim_offset();
        if off == self.anim_offset {
            return;
        }
        let Some((_, clips, acts, events)) = self.clip_sets.iter().find(|s| s.0 == off).or_else(|| self.clip_sets.first()).cloned() else { return };
        crate::logln!("{}: animation offset {} -> {off}", self.name, self.anim_offset);
        self.anim_offset = off;
        self.idle0 = clips.idle;
        self.clips = clips;
        self.act_clips = acts;
        self.event_clips = events;
        if let (Some(c), false) = (self.clips.idle, self.forced || matches!(self.state, AiState::Attack | AiState::Stagger | AiState::Dead)) {
            self.anim.play(c, true, 0.2);
        }
    }

    pub fn model(&self) -> Affine {
        model_matrix(self.pos, self.facing)
    }

    /// Where it returns to when it has nothing to fight: its placement, or for a summoned
    /// phantom the hero it follows ([`Npc::lead`]).
    pub fn anchor(&self) -> [f32; 3] {
        self.lead.filter(|_| self.ally).unwrap_or(self.home)
    }

    /// How it is drawn ([`Look`]). A dying NPC pales as it fades ([`ASH_WHITE`]); a summoned
    /// phantom is see-through and white all over (DS1's white phantoms; the glowing outline
    /// needs the FFX effects).
    /// Hides in `skin` (its skin matrices) the right weapon not in hand ([`Human::parts`]).
    pub fn hide_parts(&self, chr: &Character, skin: &mut [Affine]) {
        let Some(h) = &self.human else { return };
        let Some(off) = h.parts[1 - h.slot].as_deref().filter(|&p| h.parts[h.slot].as_deref() != Some(p)) else { return };
        for p in chr.parts.iter().filter(|p| p.name == off) {
            let n = p.binding.map.len().max(1);
            if let Some(s) = skin.get_mut(p.first_slot..p.first_slot + n) {
                s.fill([[0.0; 4]; 3]);
            }
        }
    }

    pub fn look(&self) -> Look {
        let ash = if self.ally && !self.dead() { PHANTOM_WHITE } else { ASH_WHITE * (1.0 - self.opacity) };
        Look { alpha: self.opacity, ash, mask: self.disp_mask }
    }

    /// Its unbroken tail part ([`NpcPart`] group 1), if any.
    pub fn tail_part(&self) -> Option<usize> {
        self.parts.iter().position(|p| p.group == 1 && p.hp > 0.0)
    }

    pub fn dead(&self) -> bool {
        self.state == AiState::Dead
    }

    /// Bodies stay where they fell (DS1's hollows) unless their death clip faded them out.
    pub fn visible(&self) -> bool {
        self.enabled && !(self.dead() && self.opacity <= 0.0)
    }

    /// Engaged with the player (for the HUD).
    pub fn engaged(&self) -> bool {
        matches!(self.state, AiState::Chase | AiState::Attack | AiState::Stagger | AiState::Thrown)
    }

    /// Parried by the hero: stunned in the parry clip (riposte window open).
    pub fn parried(&mut self) -> bool {
        let Some(c) = self.clips.parried.filter(|_| !self.dead() && self.state != AiState::Thrown) else { return false };
        crate::logln!("{}: parried", self.name);
        self.state = AiState::Stagger;
        self.judge = None;
        self.stats.hostile = true;
        play_once(&mut self.anim, c, 0.05);
        true
    }

    /// Riposte window: inside the parry stun's TAE JumpTable 24 (first 2 s without one).
    pub fn riposte_open(&self, chr: &Character) -> bool {
        self.state == AiState::Stagger
            && self.clips.parried == Some(self.anim.clip)
            && match clip_events(chr, &self.anim).filter(|e| e.jump_start(&[24]).is_some()) {
                Some(e) => e.jump_open(24, self.anim.time),
                None => self.anim.time < 2.0,
            }
    }

    /// Becomes the victim of a backstab/riposte: placed at `pos` facing `facing`.
    pub fn thrown(&mut self, riposte: bool, pos: [f32; 3], facing: f32) -> bool {
        let Some(c) = (if riposte { self.clips.riposted } else { self.clips.backstabbed }) else { return false };
        self.state = AiState::Thrown;
        self.judge = None;
        self.stats.hostile = true;
        self.pos = pos;
        self.facing = facing;
        play_once(&mut self.anim, c, 0.05);
        true
    }

    fn set_loop(&mut self, clip: Option<usize>) {
        if let Some(c) = clip {
            self.anim.play(c, true, 0.2);
        }
    }

    /// Applies damage; any hit makes the NPC hostile. Returns true if it died.
    pub fn hurt(&mut self, dmg: f32) -> bool {
        self.hurt_poise(dmg, f32::INFINITY)
    }

    /// Damage with poise: NPCs with poise (NpcParam superArmorDurability) only stagger once
    /// it is broken; throw victims keep playing their throw clip.
    pub fn hurt_poise(&mut self, dmg: f32, poise_dmg: f32) -> bool {
        if self.dead() || self.invincible {
            return false;
        }
        if self.state == AiState::Thrown {
            self.stats.hp = (self.stats.hp - dmg).max(if self.immortal { 1.0 } else { 0.0 });
            if self.stats.hp <= 0.0 {
                crate::logln!("{}: died (thrown)", self.name);
                self.state = AiState::Dead;
                self.dead_time = 0.0;
                return true;
            }
            return false;
        }
        if self.stats.max_poise > 0.0 && self.stats.hp > dmg {
            self.stats.poise -= poise_dmg;
            if self.stats.poise > 0.0 {
                self.stats.hp -= dmg;
                self.stats.hostile = true;
                crate::logln!("{}: poise holds ({:.0})", self.name, self.stats.poise);
                return false;
            }
            self.stats.poise = self.stats.max_poise;
        }
        self.stats.hp = (self.stats.hp - dmg).max(if self.immortal { 1.0 } else { 0.0 });
        self.stats.hostile = true;
        self.damaged = true;
        let flinch = self.clips.hit.filter(|_| !self.forced);
        if self.stats.hp <= 0.0 || flinch.is_some() {
            self.judge = None;
        }
        if self.stats.hp <= 0.0 {
            self.die();
            true
        } else {
            if let Some(c) = flinch {
                self.state = AiState::Stagger;
                play_once(&mut self.anim, c, 0.05);
            } else if self.state != AiState::Attack {
                // No flinch animation (bosses such as the Asylum Demon): hits never interrupt.
                self.state = AiState::Chase;
            }
            false
        }
    }

    fn die(&mut self) {
        crate::logln!("{}: died", self.name);
        self.state = AiState::Dead;
        self.dead_time = 0.0;
        self.judge = None;
        if let Some(c) = self.clips.death {
            play_once(&mut self.anim, c, 0.1);
        }
    }

    /// Applies a SpEffect (hit or event). Returns the outcome and whether it killed the NPC.
    pub fn apply_effect(&mut self, def: &crate::speffect::Def) -> (crate::speffect::Outcome, bool) {
        if self.dead() || self.invincible {
            return (crate::speffect::Outcome::Resisted, false);
        }
        let (o, c) = self.effects.apply(def, self.stats.max_hp);
        crate::logln!("{}: speffect {} {o:?}", self.name, def.id);
        (o, self.effect_change(c.hp))
    }

    /// Advances SpEffects (status damage, regeneration). Returns true if they killed the NPC.
    pub fn tick_effects(&mut self, dt: f32) -> bool {
        if self.effects.idle() {
            return false;
        }
        if self.dead() {
            self.effects.clear_all();
            return false;
        }
        let c = self.effects.update(dt, self.stats.max_hp);
        self.effect_change(c.hp)
    }

    /// Status damage: no flinch, no poise loss; respects event immortality.
    fn effect_change(&mut self, hp: f32) -> bool {
        if hp == 0.0 || self.invincible {
            return false;
        }
        let cap = self.stats.max_hp * self.effects.mods().max_hp_rate / self.hp_scale;
        self.stats.hp = (self.stats.hp - hp).min(cap).max(if self.immortal { 1.0 } else { 0.0 });
        if self.stats.hp <= 0.0 {
            self.die();
            return true;
        }
        false
    }

    /// Back to the MSB placement with its starting HP (player death / rest).
    pub fn reset(&mut self) {
        self.pos = self.home;
        self.facing = self.home_facing;
        self.stats.hp = self.spawn_hp();
        self.stats.poise = self.stats.max_poise;
        self.stats.hostile = self.hostile0;
        self.state = AiState::Idle;
        self.judge = None;
        self.cooldown = 0.0;
        self.dead_time = 0.0;
        self.route.clear();
        self.route_age = f32::MAX;
        self.seen = false;
        self.knocked = [0.0; 2];
        self.sense_age = SIGHT_INTERVAL;
        if let Some(b) = &mut self.brain {
            b.clear();
        }
        self.cmd = None;
        self.ai_requests = [0; 4];
        self.invincible = false;
        self.forced = false;
        self.effects.clear_all();
        self.opacity = 1.0;
        // A summoned phantom goes home (the hero died, or the map reloaded); the scripts place
        // its sign again.
        if self.ally {
            self.enabled = false;
        }
        (self.ally, self.leaving, self.fog_walk, self.lead) = (false, false, 0.0, None);
        // The scripts make its parts again and hide what was cut (the event's own flag).
        self.disp_mask = self.stats.disp_mask.unwrap_or(u64::MAX);
        self.parts.clear();
        self.messages.clear();
        self.tail.clear();
        self.effects.set_resident(&self.resident);
        self.sync_anim_offset();
        self.clips.idle = self.idle0;
        if let Some(c) = self.start_pose {
            self.posed = true;
            self.clips.idle = Some(c);
        }
        if let Some(c) = self.clips.idle {
            self.anim.play(c, true, 0.0);
        }
    }

    fn event_clip(&self, id: i32) -> Option<usize> {
        self.event_clips.iter().chain(&self.act_clips).find(|a| a.0 == id).map(|a| a.1)
    }

    /// EMEVD Force/RequestAnimationPlayback: plays an event animation (e.g. a boss dropping
    /// into its arena) with its full root motion; looped ones replace the idle. False if the
    /// character has no such clip.
    pub fn force_anim(&mut self, id: i32, looped: bool) -> bool {
        let Some(c) = self.event_clip(id) else { return false };
        if looped {
            self.clips.idle = Some(c);
            self.anim.play(c, true, 0.2);
            return true;
        }
        play_once(&mut self.anim, c, 0.1);
        self.state = AiState::Attack;
        self.judge = None;
        self.forced = true;
        true
    }

    /// EMEVD SetSpecialAnimationS: the waiting animation (-1 the normal idle) and the cancel
    /// animation that ends it. Clearing the wait of an NPC that is waiting (its start pose or
    /// a waiting animation) plays the cancel clip at once, as a forced clip with its root
    /// motion: New Londo's ambushers climb up onto the ledge they hung under (9000 -> 9060).
    /// Set along with a wait, it plays when the NPC engages.
    pub fn special_anims(&mut self, waiting: i32, cancel: i32) {
        self.cancel_anim = (cancel >= 0).then_some(cancel);
        let waiting_now = self.posed || self.clips.idle != self.idle0;
        if waiting < 0 && waiting_now {
            if let Some(c) = self.cancel_anim.take() {
                self.posed = false;
                self.set_waiting_anim(-1);
                if self.force_anim(c, false) {
                    crate::logln!("{}: leaves its pose with {c}", self.name);
                }
                return;
            }
        }
        self.set_waiting_anim(waiting);
    }

    /// EMEVD SetSpecialAnimationS waiting animation (-1 restores the normal idle).
    pub fn set_waiting_anim(&mut self, id: i32) {
        let c = if id < 0 { self.idle0 } else { self.event_clip(id).or(self.idle0) };
        if self.clips.idle != c {
            self.clips.idle = c;
            if let (Some(c), false) = (c, self.forced || matches!(self.state, AiState::Attack | AiState::Stagger | AiState::Dead)) {
                self.anim.play(c, true, 0.2);
            }
        }
    }

    /// What the Lua brain sees this frame.
    pub fn sense(&self, target: Option<([f32; 3], f32, f32)>) -> crate::aigoal::Sense {
        let s = crate::aigoal::Sense {
            pos: self.pos,
            facing: self.facing,
            home: self.anchor(),
            hp_rate: self.stats.hp / self.stats.max_hp.max(1.0),
            target,
            busy: matches!(self.state, AiState::Attack | AiState::Stagger | AiState::Thrown),
            acts: self.acts,
            act_missing: self.act_missing,
            damaged: self.damaged,
            dists: self.stats.think_dists,
            event_request: self.ai_requests,
            // ARM_L 0, ARM_R 1.
            weapon_index: self.human.as_ref().map_or([0; 2], |h| [0, h.slot as i32]),
            weapon_cate: self.human.as_ref().map_or([0; 2], |h| [h.left_cate, h.right_cate[h.slot]]),
            effects: {
                let mut e = [0; 16];
                for (k, id) in self.effects.ids().into_iter().take(16).enumerate() {
                    e[k] = id;
                }
                e
            },
        };
        s
    }

    /// Executes a brain command in the Chase state; returns the root displacement.
    fn run_cmd(&mut self, cmd: crate::aigoal::AiCmd, dt: f32) -> [f32; 2] {
        use crate::aigoal::AiCmd;
        let ang_to = |p: [f32; 3], s: &Npc| (p[0] - s.pos[0]).atan2(p[2] - s.pos[2]);
        let step = |s: &Npc, dir: f32, walk: bool| {
            let v = s.clips.speed[if walk { 0 } else { 1 }];
            [dir.sin() * v * dt, dir.cos() * v * dt]
        };
        match cmd {
            AiCmd::Act { anim } if self.human.is_some() && NPC_ATK_WEAPON_MOVES.contains(&anim) => {
                // A change of weapon: the right hand's slot (an empty one stays as it is).
                if let Some(h) = self.human.as_mut() {
                    let slot = match anim {
                        13 => Some(0),
                        14 => Some(1),
                        _ => None,
                    };
                    if let Some(k) = slot.filter(|&k| h.right[k] > 0) {
                        h.slot = k;
                    }
                    crate::logln!("{}: act {anim}: right hand {} (slot {})", self.name, h.weapon(), h.slot);
                }
                self.acts += 1;
                [0.0, 0.0]
            }
            AiCmd::Act { anim } => {
                match self.act_clips.iter().find(|a| a.0 == anim) {
                    Some(&(_, clip)) => {
                        crate::logln!("{}: act {anim}", self.name);
                        self.acts += 1;
                        self.state = AiState::Attack;
                        self.judge = None;
                        play_once(&mut self.anim, clip, 0.15);
                    }
                    None => {
                        crate::logln!("{}: act {anim} has no clip", self.name);
                        self.act_missing = true;
                    }
                }
                [0.0, 0.0]
            }
            AiCmd::Move { to, walk } => {
                let h = self.heading(to, dt);
                if self.turn_to(h, dt).abs() < TURN_IN_PLACE {
                    let c = if walk { self.clips.walk.or(self.clips.run) } else { self.clips.run.or(self.clips.walk) };
                    self.set_loop(c.or(self.clips.idle));
                    return step(self, self.facing, walk || self.clips.run.is_none());
                }
                self.set_loop(self.clips.idle);
                [0.0, 0.0]
            }
            AiCmd::Face { to } | AiCmd::Guard { to } => {
                // Facing its own spot (the mimic's TARGET_SELF wait) keeps the current facing.
                if (to[0] - self.pos[0]).hypot(to[2] - self.pos[2]) > 0.3 {
                    self.turn_to(ang_to(to, self), dt);
                }
                self.set_loop(self.clips.idle);
                [0.0, 0.0]
            }
            AiCmd::Strafe { around, right, walk: _ } => {
                let a = ang_to(around, self);
                self.turn_to(a, dt);
                self.set_loop(self.clips.walk.or(self.clips.idle));
                let side = if right { a + std::f32::consts::FRAC_PI_2 } else { a - std::f32::consts::FRAC_PI_2 };
                step(self, side, true)
            }
            AiCmd::Back { from, walk: _ } => {
                let a = ang_to(from, self);
                self.turn_to(a, dt);
                self.set_loop(self.clips.walk.or(self.clips.idle));
                step(self, a + std::f32::consts::PI, true)
            }
            AiCmd::Idle => {
                self.set_loop(self.clips.idle);
                [0.0, 0.0]
            }
        }
    }

    fn turn_to(&mut self, ang: f32, dt: f32) -> f32 {
        let diff = wrap_angle(ang - self.facing);
        let r = self.stats.turn_rate * dt;
        self.facing = wrap_angle(self.facing + diff.clamp(-r, r));
        wrap_angle(ang - self.facing)
    }

    /// Sight check: inside the eye range and horizontal cone with a clear line of sight
    /// (re-tested every `SIGHT_INTERVAL`).
    fn sees(&mut self, dist: f32, ang: f32, target: [f32; 3], col: &Collider, dt: f32) -> bool {
        if dist >= self.stats.eye_dist || wrap_angle(ang - self.facing).abs() > self.stats.eye_ang * 0.5 {
            self.sense_age = SIGHT_INTERVAL;
            return false;
        }
        self.sense_age += dt;
        if self.sense_age >= SIGHT_INTERVAL {
            self.sense_age = 0.0;
            let eye = [self.pos[0], self.pos[1] + 1.4, self.pos[2]];
            let v = [target[0] - eye[0], target[1] + 1.4 - eye[1], target[2] - eye[2]];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-4);
            let dir = [v[0] / len, v[1] / len, v[2] / len];
            self.seen = col.raycast(eye, dir, len).is_none_or(|h| h.0 > len - 0.5);
        }
        self.seen
    }

    /// Heading towards `goal`: along the navmesh route (replanned every 0.5 s) when one
    /// exists, otherwise straight at it.
    fn heading(&mut self, goal: [f32; 3], dt: f32) -> f32 {
        let straight = (goal[0] - self.pos[0]).atan2(goal[2] - self.pos[2]);
        let Some(nav) = &self.nav else { return straight };
        self.route_age += dt;
        if self.route_age > 0.5 {
            self.route_age = 0.0;
            self.route = nav.path(self.pos, goal).map(|p| p[1..].to_vec()).unwrap_or_default();
        }
        let hd = |w: &[f32; 3]| ((w[0] - self.pos[0]).powi(2) + (w[2] - self.pos[2]).powi(2)).sqrt();
        while self.route.len() > 1 && hd(&self.route[0]) < 0.6 {
            self.route.remove(0);
        }
        match self.route.first() {
            Some(w) if hd(w) > 0.05 => (w[0] - self.pos[0]).atan2(w[2] - self.pos[2]),
            _ => straight,
        }
    }

    /// One AI + animation step. `target` is the hero position (None when dead/absent).
    pub fn update(&mut self, dt: f32, target: Option<[f32; 3]>, col: &Collider, chr: &Character) {
        if !self.animated || self.frozen {
            return;
        }
        let clips = &chr.anims.clips;
        let dt = dt.clamp(0.0, 0.1);
        let (c0, t0) = (self.anim.clip, self.anim.time);
        self.anim.advance(dt, clips);
        let t1 = self.anim.time;
        if self.state == AiState::Dead {
            self.opacity = death_opacity(chr, self.anim.clip, t1) * if self.ally { PHANTOM_OPACITY } else { 1.0 };
        }
        // A hollow noticing the hero gets up from its start pose for good (until a rest).
        if self.posed && self.engaged() && !self.forced {
            self.posed = false;
            if self.clips.idle == self.start_pose {
                self.clips.idle = self.idle0;
            }
            if let Some(c) = self.cancel_anim.take() {
                self.force_anim(c, false);
            }
        }
        // TAE event 66: the clip applies a SpEffect as it passes (the mimic waking: 5420).
        // A new clip (forced ones start at 0) drops the last clip's event messages.
        if self.anim.clip != c0 || t1 < t0 || t0 <= 0.0 {
            self.messages.clear();
        }
        if let Some(ev) = chr.anims.clip_names.get(self.anim.clip).and_then(|n| chr.anims.events(n)) {
            // From the clip's very start (a new clip, or time 0) the events at 0 count too.
            let from = if self.anim.clip == c0 && t1 >= t0 && t0 > 0.0 { t0 } else { -1.0 };
            self.tae_effects.extend(ev.events.iter().filter(|e| e.kind == 66 && e.start > from && e.start <= t1).map(|e| e.arg_i32(0) as i64).filter(|&id| id > 0));
            // TAE event 231: an event message the scripts wait for (held until the next clip).
            for m in ev.events.iter().filter(|e| e.kind == 231 && e.start > from && e.start <= t1).map(|e| e.arg_i32(0)) {
                if !self.messages.contains(&m) {
                    self.messages.push(m);
                }
            }
            self.sounds.extend(tae_sounds(chr, self.anim.clip, from, t1, 0));
            if !self.dead() {
                self.shots.extend(ev.events.iter().filter(|e| e.kind == 2 && e.start > from && e.start <= t1).map(|e| (e.arg_i32(0).clamp(-1, i16::MAX as i32) as i16, e.arg_i32(2))));
                if let Some(h) = self.human.as_mut() {
                    h.cast_fired |= ev.events.iter().any(|e| e.kind == CAST_EVENT && e.start > from && e.start <= t1);
                }
            }
        }
        self.cooldown -= dt;
        // Through a fog gate along its facing (the script turned it first), no AI meanwhile.
        if self.fog_walk > 0.0 && !self.dead() {
            let step = (NPC_FOG_WALK_SPEED * dt).min(self.fog_walk);
            self.fog_walk -= step;
            self.pos = [self.pos[0] + self.facing.sin() * step, self.pos[1], self.pos[2] + self.facing.cos() * step];
            if let Some(g) = col.ground(self.pos[0], self.pos[2], self.pos[1] + 0.6, 2.0) {
                self.pos[1] = g;
            }
            return;
        }
        let mut d = [0.0f32, 0.0];
        let to = target.map(|t| {
            let (dx, dz) = (t[0] - self.pos[0], t[2] - self.pos[2]);
            ((dx * dx + dz * dz).sqrt(), dx.atan2(dz), (t[1] - self.pos[1]).abs())
        });
        match self.state {
            AiState::Dead => {
                self.dead_time += dt;
                return;
            }
            AiState::Thrown => {
                if let Some(clip) = clips.get(self.anim.clip) {
                    d = root_delta(clip, t0, t1, self.facing);
                }
                if self.anim.finished(clips) {
                    self.state = AiState::Chase;
                    self.set_loop(self.clips.idle);
                }
            }
            AiState::Attack if self.forced => {
                // Event animation: root motion moves the body freely (drops, leaps), then it
                // lands on the ground below.
                if let Some(clip) = clips.get(self.anim.clip) {
                    let d = root_delta(clip, t0, t1, self.facing);
                    let dy = clip.root_at(t1.min(clip.duration))[1] - clip.root_at(t0)[1];
                    self.pos = [self.pos[0] + d[0], self.pos[1] + dy, self.pos[2] + d[1]];
                }
                if self.anim.finished(clips) {
                    self.forced = false;
                    if let Some(g) = col.ground(self.pos[0], self.pos[2], self.pos[1] + 1.0, 40.0).filter(|_| self.gravity) {
                        self.pos[1] = g;
                    }
                    self.state = AiState::Idle;
                    self.set_loop(self.clips.idle);
                }
                return;
            }
            AiState::Stagger | AiState::Attack => {
                if let Some(clip) = clips.get(self.anim.clip) {
                    d = root_delta(clip, t0, t1, self.facing);
                }
                if self.state == AiState::Attack {
                    let judge = attack_judge(chr, &self.anim);
                    if judge.is_some() && judge != self.judge {
                        self.swings += 1;
                    }
                    self.judge = judge;
                    // Track the target during the wind-up only.
                    let dur = clips.get(self.anim.clip).map_or(1.0, |c| c.duration);
                    if let Some((_, ang, _)) = to {
                        if t1 < dur * 0.35 {
                            self.turn_to(ang, dt);
                        }
                    }
                }
                // TAE JumpTable 78/79 mark where the AI may take over again (the rest of the
                // clip is recovery that DS1 only plays out when nothing else happens).
                let release = clip_events(chr, &self.anim).and_then(|e| e.jump_start(&[78, 79])).is_some_and(|s| t1 >= s && t1 > 0.0) && to.is_some();
                if self.anim.finished(clips) || release {
                    if self.state == AiState::Attack {
                        self.cooldown = 0.6 + 0.4 * (self.swings % 3) as f32;
                    }
                    self.judge = None;
                    self.state = AiState::Chase;
                    self.set_loop(self.clips.idle);
                }
            }
            AiState::Idle | AiState::Chase | AiState::Return => {
                let home = self.anchor();
                let hd = ((home[0] - self.pos[0]).powi(2) + (home[2] - self.pos[2]).powi(2)).sqrt();
                // A phantom fights whatever enemy it is given, wherever the hero has led it.
                let engaged = (self.stats.hostile || self.ally) && (self.ally || hd < self.stats.leash) && match to {
                    None => false,
                    Some((dist, _, dy)) if self.state == AiState::Chase => dist < LOSE_DIST.max(self.stats.eye_dist) && dy < AGGRO_DY,
                    Some((dist, ang, dy)) => dy < AGGRO_DY && dist < self.stats.battle_start && (dist < self.stats.ear_dist || self.sees(dist, ang, target.unwrap_or(self.pos), col, dt)),
                };
                if engaged {
                    let (dist, ang, _) = to.unwrap_or_default();
                    if self.state != AiState::Chase {
                        crate::logln!("{}: aggro at {dist:.1} m", self.name);
                    }
                    self.state = AiState::Chase;
                    if let Some(cmd) = self.cmd {
                        d = self.run_cmd(cmd, dt);
                    } else if self.brain.is_some() {
                        // Its Lua AI decides from the next tick (the closed mimic only waits);
                        // the built-in fallback must not swing first.
                        self.set_loop(self.clips.idle);
                    } else {
                    let goal = target.unwrap_or(self.pos);
                    let mv_ang = if dist > 2.5 { self.heading(goal, dt) } else { ang };
                    let left = self.turn_to(mv_ang, dt);
                    let off = wrap_angle(ang - self.facing);
                    // Centre distance at which the bodies touch (hero radius ~0.4).
                    let touch = self.stats.radius + 0.4;
                    let extra = (self.stats.radius - 0.4).max(0.0);
                    let pick: Vec<usize> = self.clips.attacks.iter().filter(|a| a.1 + extra >= dist).map(|a| a.0).collect();
                    if self.cooldown <= 0.0 && off.abs() < 0.5 && !pick.is_empty() {
                        let clip = pick[self.next_attack % pick.len()];
                        self.next_attack += 1;
                        self.state = AiState::Attack;
                        self.judge = None;
                        play_once(&mut self.anim, clip, 0.15);
                    } else if dist > touch + 0.3 && left.abs() < TURN_IN_PLACE {
                        let (k, c) = if dist > 5.0 { (1, self.clips.run.or(self.clips.walk)) } else { (0, self.clips.walk.or(self.clips.run)) };
                        let v = self.clips.speed[k];
                        d = [self.facing.sin() * v * dt, self.facing.cos() * v * dt];
                        self.set_loop(c.or(self.clips.idle));
                    } else {
                        self.set_loop(self.clips.idle);
                    }
                    }
                } else if (matches!(self.state, AiState::Chase | AiState::Return) && hd > if self.ally { ALLY_FOLLOW_STOP } else { 0.5 }) || (self.ally && hd > ALLY_FOLLOW_START) {
                    // Back home; a phantom follows the hero instead (running when he is far
                    // ahead).
                    self.state = AiState::Return;
                    let ang = self.heading(home, dt);
                    if self.turn_to(ang, dt).abs() < TURN_IN_PLACE {
                        let (k, c) = if self.ally && hd > ALLY_RUN_DIST { (1, self.clips.run.or(self.clips.walk)) } else { (0, self.clips.walk) };
                        let v = self.clips.speed[k].min(hd / dt.max(1e-4));
                        d = [self.facing.sin() * v * dt, self.facing.cos() * v * dt];
                        self.set_loop(c.or(self.clips.idle));
                    } else {
                        self.set_loop(self.clips.idle);
                    }
                } else {
                    if self.state != AiState::Idle {
                        self.set_loop(self.clips.idle);
                    }
                    self.state = AiState::Idle;
                    // Turn back to the placement facing instead of snapping.
                    self.turn_to(self.home_facing, dt);
                }
            }
        }
        // A hit's push on top of its own movement.
        let k = crate::player::knock_step(&mut self.knocked, &mut self.knock_hold, self.knock_slow, dt);
        d = [d[0] + k[0], d[1] + k[1]];
        if d != [0.0, 0.0] {
            if !self.map_hits || !self.gravity {
                // Flying or perched: moves freely, keeps its height.
                self.pos = [self.pos[0] + d[0], self.pos[1], self.pos[2] + d[1]];
                return;
            }
            // Walk on the collision mesh; refuse steps off ledges.
            let np = col.slide(self.pos, d, self.stats.radius);
            if let Some(g) = col.ground(np[0], np[2], np[1] + 0.6, 2.0) {
                self.pos = [np[0], g, np[2]];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hkx::{Qs, Skeleton};
    use crate::tae;

    fn floor() -> Collider {
        Collider::new(
            vec![
                [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, -50.0]],
                [[50.0, 0.0, 50.0], [50.0, 0.0, -50.0], [-50.0, 0.0, 50.0]],
            ],
            8.0,
        )
    }

    /// Clip with linear root motion `dist` metres along -Z over `dur` seconds.
    fn clip(dur: f32, dist: f32) -> Clip {
        let n = 31;
        Clip {
            duration: dur,
            frame_duration: dur / 30.0,
            frames: n,
            root_motion: (0..n).map(|i| [0.0, 0.0, -dist * i as f32 / (n - 1) as f32, 0.0]).collect(),
            ..Default::default()
        }
    }

    fn chr_with(clips: &[(&str, Clip)]) -> Character {
        let mut chr = Character { skeleton: Skeleton { name: "t".into(), bones: vec!["Master".into()], parents: vec![-1], ref_pose: vec![Qs::default()] }, ..Default::default() };
        for (n, c) in clips {
            chr.anims.insert(n, c.clone());
        }
        chr
    }

    fn window(id: u32, start: f32, end: f32, judge: i32) -> tae::Animation {
        let mut args = vec![0u8; 12];
        args[8..12].copy_from_slice(&judge.to_le_bytes());
        tae::Animation { id, events: vec![tae::Event { start, end, kind: 1, args }] }
    }

    fn setup() -> (Character, Clips) {
        let mut chr = chr_with(&[
            ("a00_0000", clip(2.0, 0.0)),
            ("a00_0500", clip(1.0, 3.7)),
            ("a00_0700", clip(1.0, 4.0)),
            ("a23_3000", clip(1.0, 0.5)),
            ("a23_3001", clip(1.0, 0.5)),
            ("a00_0900", clip(2.0, 6.0)),
            ("a00_2000", clip(0.8, 0.2)),
            ("a00_2100", clip(2.6, 0.0)),
        ]);
        chr.anims.taes.insert("a23".into(), tae::Tae { id: 23, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![window(3000, 0.3, 0.5, 10)] });
        let speed = [1.5, clip_speed(&chr.anims.clips[1]).unwrap(), 6.0];
        let clips = Clips { idle: Some(0), run: Some(1), roll: Some(2), attacks: vec![3, 4], jump: Some(5), hit: Some(6), death: Some(7), speed, ..Default::default() };
        (chr, clips)
    }

    fn run(h: &mut Hero, c: Controls, secs: f32, col: &Collider, chr: &Character) {
        for _ in 0..(secs * 60.0) as usize {
            h.update(c, 1.0 / 60.0, col, chr);
        }
    }

    /// A gesture plays its clip once and returns to idle; it waits while the hero is busy, and
    /// rolling cuts it short where the TAE allows.
    #[test]
    fn gestures_play_once_from_idle_only() {
        let mut chr = chr_with(&[("a00_0000", clip(2.0, 0.0)), ("a00_0700", clip(0.6, 0.0)), ("a00_6801", clip(1.0, 0.0))]);
        let clips = Clips::resolve(&mut chr, &[0]);
        let praise = GESTURE_CLIPS.iter().position(|g| g.0 == "Praise the Sun").unwrap();
        assert_eq!(clips.gestures.iter().filter(|g| g.is_some()).count(), 1);
        let col = floor();
        let mut h = Hero::new([0.0; 3], 0.0, clips);
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        assert!(!h.gesture(0), "a gesture without its clip does nothing");
        assert!(h.gesture(praise));
        assert_eq!((h.action, h.anim.clip), (Action::Gesture, h.clips.gestures[praise].unwrap()));
        assert!(!h.gesture(praise), "not again mid-gesture");
        run(&mut h, Controls::default(), 1.3, &col, &chr);
        assert_eq!(h.action, Action::Idle, "back to idle when the clip ends");
        h.hurt(1000.0);
        run(&mut h, Controls::default(), 0.5, &col, &chr);
        assert!(!h.gesture(praise), "no gestures when dead");
    }

    /// Resting at a bonfire: sits down (a00_7802), stays seated (7800, looping, no walking off)
    /// until he gets up (7801), then stands again.
    #[test]
    fn bonfire_rest_sits_stays_seated_and_rises() {
        let mut chr = chr_with(&[("a00_0000", clip(2.0, 0.0)), ("a00_2000", clip(0.8, 0.0)), ("a00_7802", clip(1.0, 0.0)), ("a00_7800", clip(2.0, 0.0)), ("a00_7801", clip(1.0, 0.0))]);
        let clips = Clips::resolve(&mut chr, &[0]);
        let r = clips.rest.expect("rest clips");
        let col = floor();
        let mut h = Hero::new([0.0; 3], 0.0, clips);
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        assert!(h.sit());
        assert_eq!((h.action, h.anim.clip, h.seated()), (Action::Rest(0), r[0], false));
        run(&mut h, Controls::default(), 1.2, &col, &chr);
        assert_eq!((h.action, h.anim.clip, h.seated()), (Action::Rest(1), r[1], true));
        let at = h.body.pos;
        run(&mut h, Controls { mv: [0.0, 1.0], ..Default::default() }, 3.0, &col, &chr);
        assert_eq!((h.action, h.body.pos), (Action::Rest(1), at), "seated through the loop, no walking off");
        h.rise();
        assert_eq!((h.action, h.anim.clip), (Action::Rest(2), r[2]));
        run(&mut h, Controls::default(), 1.2, &col, &chr);
        assert_eq!(h.action, Action::Idle);
    }

    /// The Estus drink plays raise (a00_7585), drink (7586) and lower (7587); the heal lands on
    /// the drink clip's TAE item-effect event, and a hit before it costs the charge but heals
    /// nothing.
    #[test]
    fn estus_drink_raises_drinks_lowers_and_heals_on_the_tae_event() {
        let mut chr = chr_with(&[("a00_0000", clip(2.0, 0.0)), ("a00_2000", clip(0.8, 0.0)), ("a00_7585", clip(0.5, 0.0)), ("a00_7586", clip(1.0, 0.0)), ("a00_7587", clip(0.5, 0.0))]);
        let effect = tae::Event { start: 0.3, end: 0.33, kind: ITEM_EFFECT_EVENT, args: vec![1, 0, 0, 0] };
        let weapon = |start: f32, k: i32| tae::Event { start, end: start + 0.03, kind: WEAPON_SHOW_EVENT, args: [3100, k].iter().flat_map(|a| a.to_le_bytes()).collect() };
        let anims = vec![tae::Animation { id: 7585, events: vec![weapon(0.4, 6)] }, tae::Animation { id: 7586, events: vec![effect] }, tae::Animation { id: 7587, events: vec![weapon(0.3, 5)] }];
        chr.anims.taes.insert("a00".into(), tae::Tae { id: 0, references: Default::default(), files: Default::default(), loops: Default::default(), animations: anims });
        let clips = Clips::resolve(&mut chr, &[0]);
        let d = clips.drink.expect("drink clips");
        let col = floor();
        let mut h = Hero::new([0.0; 3], 0.0, clips);
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        h.hp = 100.0;
        h.update(Controls { use_item: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!((h.action, h.anim.clip, h.estus.charges), (Action::Drink(0), d[0], ESTUS_MAX - 1));
        h.update(Controls { attack: true, use_item: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Drink(0), "no attacking or second drink mid-drink");
        run(&mut h, Controls::default(), 0.6, &col, &chr);
        assert_eq!((h.action, h.anim.clip, h.hp), (Action::Drink(1), d[1], 100.0), "drinking, not healed yet");
        assert!(h.right_hidden, "the weapon is put away for the flask");
        run(&mut h, Controls::default(), 0.25, &col, &chr);
        assert_eq!(h.hp, 100.0 + ESTUS_HEAL, "heals on the event");
        run(&mut h, Controls::default(), 0.8, &col, &chr);
        assert_eq!((h.action, h.anim.clip), (Action::Drink(2), d[2]), "lowers the flask");
        run(&mut h, Controls::default(), 0.6, &col, &chr);
        assert!(!h.right_hidden, "and takes the weapon back");
        assert_eq!(h.action, Action::Idle);
        assert_eq!(h.hp, 100.0 + ESTUS_HEAL, "healed once");
        // Hit while raising the flask: the charge is gone, no heal.
        h.update(Controls { use_item: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        let hp = h.hp - 10.0;
        h.hurt(10.0);
        run(&mut h, Controls::default(), 3.0, &col, &chr);
        assert_eq!((h.hp, h.estus.charges, h.estus.pending), (hp, ESTUS_MAX - 2, false));
        assert!(!h.right_hidden, "a hit mid-drink brings the weapon back");
        assert_eq!(h.action, Action::Idle);
    }

    #[test]
    fn best_dir_picks_closest_clip() {
        let set = [(1, [0.0, 1.0]), (2, [0.0, -1.0]), (3, [-1.0, 0.0]), (4, [1.0, 0.0])];
        assert_eq!(best_dir(&set, [0.9, 0.2]), Some(4));
        assert_eq!(best_dir(&set, [0.1, -0.8]), Some(2));
        assert_eq!(best_dir(&[], [0.0, 1.0]), None);
    }

    #[test]
    fn hero_guard_parry_and_poise() {
        use crate::combat::{Attack, Guard};
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        let front = [0.0, 0.0, 2.0];
        let atk = Attack { stam_dmg: 20.0, poise_dmg: 10.0, ..Attack::new(100.0, 0.3, [-1, -1]) };
        // Unguarded with poise 30: the first hit is tanked, the poise-breaking one staggers.
        h.max_poise = 30.0;
        h.poise = 30.0;
        let hp0 = h.hp;
        assert_eq!(h.receive(&atk, front).0, HitResult::Hurt);
        assert!(h.hp < hp0 && h.action == Action::Idle && h.poise == 20.0);
        h.poise = 5.0;
        h.receive(&atk, front);
        assert_eq!((h.action, h.poise), (Action::Hit, 30.0));
        run(&mut h, Controls::default(), 1.0, &col, &chr);
        // Guarding with a 100% shield: no HP loss, stamina drained.
        h.guard = Some(Guard { cut: 100.0, elem_cut: [0.0; 3], stability: 50.0, parry: true, material: crate::combat::FLESH_MATERIAL });
        h.guarding = true;
        let (hp, st) = (h.hp, h.stamina);
        assert_eq!(h.receive(&atk, front), (HitResult::Blocked, 0.0));
        assert!(h.hp == hp && (st - h.stamina - 10.0).abs() < 1e-3);
        // Attacks from behind bypass the shield.
        h.action = Action::Idle;
        h.guarding = true;
        assert_eq!(h.receive(&atk, [0.0, 0.0, -2.0]).0, HitResult::Hurt);
        // Out of stamina: guard break.
        h.action = Action::Idle;
        h.guarding = true;
        h.stamina = 5.0;
        assert_eq!(h.receive(&atk, front).0, HitResult::GuardBroken);
        assert!(!h.guarding && h.stamina == 0.0);
        // Open parry window deflects without damage.
        h.parry_open = true;
        let hp = h.hp;
        assert_eq!(h.receive(&atk, front), (HitResult::Parried, 0.0));
        assert_eq!(h.hp, hp);
    }

    #[test]
    fn a_knock_moves_the_hero_but_not_in_a_scripted_clip_or_a_backstab() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        h.knock_back([0.0, -1.0], 0.45, crate::combat::DEFAULT_KNOCK_TIME);
        run(&mut h, Controls::default(), 1.0, &col, &chr);
        assert!((h.body.pos[2] + 0.45).abs() < 0.05 && h.body.pos[0].abs() < 1e-3, "{:?}", h.body.pos);
        // The mimic's bite (a scripted clip) holds him where he is.
        let at = h.body.pos;
        h.action = Action::Event;
        h.knock_back([0.0, -1.0], 1.8, crate::combat::DEFAULT_KNOCK_TIME);
        assert_eq!(h.body.knocked, [0.0; 2]);
        h.action = Action::Throw;
        h.knock_back([0.0, -1.0], 1.8, crate::combat::DEFAULT_KNOCK_TIME);
        assert_eq!((h.body.knocked, h.body.pos), ([0.0; 2], at));
    }

    #[test]
    fn runs_camera_relative_at_clip_speed() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        // Camera looking +X (yaw pi/2): stick forward runs towards +X and turns the hero.
        run(&mut h, Controls { mv: [0.0, 1.0], cam_yaw: std::f32::consts::FRAC_PI_2, ..Default::default() }, 1.0, &col, &chr);
        assert_eq!(h.action, Action::Run);
        assert!((h.facing - std::f32::consts::FRAC_PI_2).abs() < 0.01, "{}", h.facing);
        assert!(h.body.pos[0] > 3.0 && h.body.pos[0] < 3.8, "{:?}", h.body.pos);
        run(&mut h, Controls::default(), 0.1, &col, &chr);
        assert_eq!(h.action, Action::Idle);
    }

    #[test]
    fn god_mode_keeps_hp_and_stamina() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        h.god = true;
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        assert!(h.hurt(h.max_hp * 10.0));
        assert!(!h.dead(), "a lethal hit does nothing");
        run(&mut h, Controls::default(), 2.0, &col, &chr);
        h.update(Controls { mv: [0.0, 1.0], roll: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!((h.action, h.hp, h.stamina), (Action::Roll, h.max_hp, h.max_stamina), "rolling costs nothing");
        h.god = false;
        h.hurt(h.max_hp * 10.0);
        assert!(h.dead());
    }

    #[test]
    fn roll_uses_root_motion_then_returns_to_idle() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        h.update(Controls { mv: [0.0, 1.0], roll: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Roll);
        assert!(h.stamina < h.max_stamina - ROLL_COST + 1.0);
        run(&mut h, Controls::default(), 1.2, &col, &chr);
        assert_eq!(h.action, Action::Idle);
        // Root motion -Z in model space moves the hero forward (+Z for facing 0).
        assert!((h.body.pos[2] - 4.0).abs() < 0.15, "{:?}", h.body.pos);
    }

    #[test]
    fn equip_load_picks_the_roll_and_overloading_walks() {
        let (mut chr, mut clips) = setup();
        chr.anims.insert("a00_0720", clip(1.0, 2.0)); // fat roll: 2 m
        let light = RollSet { roll: Some(2), ..Default::default() };
        let fat = RollSet { roll: Some(8), ..Default::default() };
        clips.tiers = vec![light.clone(), RollSet::default(), fat, RollSet::default()];
        assert_eq!([0, 1, 2, 3, 9].map(|t| clips.clone().set_tier(t)), [0, 0, 2, 2, 2], "missing tiers use lighter clips");
        assert_eq!(Clips::default().set_tier(2), 0);
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        h.set_load(2);
        assert!(!h.overloaded && h.clips.roll == Some(8));
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        h.update(Controls { mv: [0.0, 1.0], roll: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 1.2, &col, &chr);
        assert!((h.body.pos[2] - 2.0).abs() < 0.15, "fat roll: {:?}", h.body.pos);
        // Overloaded: sprinting and running become walking.
        h.set_load(3);
        assert!(h.overloaded);
        let z0 = h.body.pos[2];
        run(&mut h, Controls { mv: [0.0, 1.0], sprint: true, ..Default::default() }, 1.0, &col, &chr);
        assert_eq!(h.action, Action::Walk);
        assert!(h.body.pos[2] - z0 < 1.7, "walk speed: {:?}", h.body.pos);
        h.set_load(0);
        assert!(!h.overloaded && h.clips.roll == Some(2));
    }

    #[test]
    fn attack_combo_chains_and_exposes_judge() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Attack(0));
        run(&mut h, Controls::default(), 0.35, &col, &chr);
        assert_eq!((h.judge, h.swings), (Some(10), 1));
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        assert_eq!(h.action, Action::Attack(1));
        assert_eq!(h.judge, None, "second clip has no window");
        run(&mut h, Controls::default(), 1.2, &col, &chr);
        assert_eq!(h.action, Action::Idle);
    }

    /// Two kinds of attack: R2 runs its own chain (3300, 3301)
    /// with its own stamina cost; a light press after it starts the light chain over.
    #[test]
    fn heavy_attacks_chain_separately_and_cost_more() {
        let (chr, mut clips) = setup();
        clips.heavy = vec![4, 3];
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        h.heavy_cost = 30.0;
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        h.update(Controls { heavy: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Attack(HEAVY));
        assert!((h.stamina - (h.max_stamina - 30.0)).abs() < 1.0, "{}", h.stamina);
        // Buffered R2 during the swing: the heavy chain's second swing.
        h.update(Controls { heavy: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.95, &col, &chr);
        assert_eq!(h.action, Action::Attack(HEAVY + 1));
        // R1 after R2: the light chain from its first swing.
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.95, &col, &chr);
        assert_eq!(h.action, Action::Attack(0));
    }

    fn ev(kind: u32, start: f32, end: f32, arg0: i32) -> tae::Event {
        let mut args = vec![0u8; 12];
        args[0..4].copy_from_slice(&arg0.to_le_bytes());
        tae::Event { start, end, kind, args }
    }

    #[test]
    fn tae_jump_tables_cancel_rolls_and_chain_attacks_early() {
        let (mut chr, clips) = setup();
        // Roll: i-frames 0.05-0.3 (type 307 [0, 4, 504] as in a00_0700), movement takeover
        // (JumpTable 11) from 0.5 s.
        let mut iframes = ev(307, 0.05, 0.3, 0);
        iframes.args[4..8].copy_from_slice(&4i32.to_le_bytes());
        chr.anims.taes.insert("a00".into(), tae::Tae { id: 0, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![tae::Animation { id: 700, events: vec![iframes, ev(0, 0.5, 1.0, 11)] }] });
        // First attack: hit window 0.1-0.2, combo window (JumpTable 4) from 0.3 s.
        let mut a = window(3000, 0.1, 0.2, 10);
        a.events.push(ev(0, 0.3, 1.0, 4));
        chr.anims.taes.insert("a23".into(), tae::Tae { id: 23, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![a] });
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        let fwd = Controls { mv: [0.0, 1.0], ..Default::default() };
        h.update(Controls { roll: true, ..fwd }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Roll);
        run(&mut h, fwd, 0.2, &col, &chr);
        assert!(h.invulnerable());
        run(&mut h, fwd, 0.15, &col, &chr);
        assert!(!h.invulnerable(), "i-frames end at the TAE window ({})", h.anim.time);
        run(&mut h, fwd, 0.2, &col, &chr);
        assert_eq!(h.action, Action::Run, "movement cancels the roll at 0.5 s of 1.0");
        // Attack pressed early is buffered and chains as soon as JumpTable 4 opens.
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.32, &col, &chr);
        assert_eq!(h.action, Action::Attack(1));
        // The chain wraps back to the first swing.
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.65, &col, &chr);
        assert_eq!(h.action, Action::Attack(0));
    }

    #[test]
    fn falls_play_the_fall_loop_then_land() {
        let (mut chr, mut clips) = setup();
        chr.anims.insert("a00_1500", clip(0.8, 0.0));
        chr.anims.insert("a00_1750", clip(0.6, 0.0));
        chr.anims.insert("a00_1755", clip(0.6, 0.0));
        chr.anims.insert("a00_1760", clip(0.6, 0.0));
        chr.anims.insert("a00_6066", clip(0.8, 0.0));
        chr.anims.insert("a00_6067", clip(2.5, 0.0));
        clips.fall = Some(8);
        clips.land = Some(9);
        clips.land_mid = Some(10);
        clips.land_heavy = Some(11);
        clips.fall_death = Some(12);
        clips.fall_dead = Some(13);
        let col = floor();
        // The clips he plays falling from `y`, in order.
        let drop_as = |y: f32, god: bool| {
            let mut h = Hero::new([0.0, y, 0.0], 0.0, clips.clone());
            h.god = god;
            let mut seen = Vec::new();
            for _ in 0..240 {
                h.update(Controls::default(), 1.0 / 60.0, &col, &chr);
                if matches!(h.action, Action::Fall | Action::Land | Action::Death) && seen.last() != Some(&(h.action, h.anim.clip)) {
                    seen.push((h.action, h.anim.clip));
                }
            }
            (seen, h)
        };
        let drop = |y: f32| drop_as(y, false);
        let (seen, h) = drop(2.5);
        assert_eq!(seen, [(Action::Fall, 8), (Action::Land, 9)], "a short drop lands lightly");
        assert_eq!((h.hp, h.action), (h.max_hp, Action::Idle));
        // Higher, still unhurt: the medium landing; past the safe height: the heavy one.
        assert_eq!(drop(LAND_MID_DROP + 1.0).0, [(Action::Fall, 8), (Action::Land, 10)]);
        let (seen, h) = drop(crate::player::FALL_SAFE + 2.0);
        assert_eq!(seen, [(Action::Fall, 8), (Action::Land, 11)]);
        assert!(h.hp < h.max_hp);
        // Past the height that kills: the flail, then the fall's own death.
        let (seen, h) = drop(crate::player::FALL_LETHAL + 3.0);
        assert_eq!(seen, [(Action::Fall, 8), (Action::Fall, 12), (Action::Death, 13)], "DS1's fatal fall");
        assert!(h.dead());
        // God mode survives it, so no flail.
        let (seen, h) = drop_as(crate::player::FALL_LETHAL + 3.0, true);
        assert!(!seen.iter().any(|s| s.1 >= 12) && !h.dead(), "{seen:?}");
        // Into the abyss: dead in the air, still flailing.
        let mut h = Hero::new([0.0, 500.0, 0.0], 0.0, clips.clone());
        for _ in 0..400 {
            h.update(Controls::default(), 1.0 / 60.0, &Collider::new(Vec::new(), 8.0), &chr);
        }
        assert_eq!((h.dead(), h.anim.clip), (true, 12), "the abyss");
    }

    #[test]
    fn walking_slowly_slows_the_walk_loop() {
        let (mut chr, mut clips) = setup();
        chr.anims.insert("a00_0200", clip(1.0, 1.5));
        clips.walk = Some(8);
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls { mv: [0.0, 0.3], ..Default::default() }, 0.5, &col, &chr);
        assert_eq!(h.action, Action::Walk);
        assert!((h.anim.rate - 0.5).abs() < 0.01, "{}", h.anim.rate);
        run(&mut h, Controls { mv: [0.0, 1.0], ..Default::default() }, 0.3, &col, &chr);
        assert_eq!(h.action, Action::Run);
        assert!((h.anim.rate - 1.0).abs() < 0.01, "{}", h.anim.rate);
    }

    #[test]
    fn stamina_gates_actions_and_regenerates() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        h.stamina = 0.0;
        h.update(Controls { mv: [0.0, 1.0], roll: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_ne!(h.action, Action::Roll);
        run(&mut h, Controls::default(), 1.0, &col, &chr);
        assert!(h.stamina > 40.0, "{}", h.stamina);
        let s = h.stamina;
        run(&mut h, Controls { mv: [0.0, 1.0], sprint: true, ..Default::default() }, 1.0, &col, &chr);
        assert!(h.stamina < s, "sprint drains");
    }

    #[test]
    fn estus_heals_after_the_drink_blocks_attacks_and_refills_on_respawn() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        run(&mut h, Controls::default(), 0.3, &col, &chr);
        h.hp = 100.0;
        h.update(Controls { use_item: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.estus.charges, ESTUS_MAX - 1);
        assert_eq!(h.hp, 100.0, "heal lands at the end of the drink");
        h.update(Controls { attack: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        assert!(!matches!(h.action, Action::Attack(_)), "no attacking mid-drink");
        run(&mut h, Controls::default(), ESTUS_TIME, &col, &chr);
        assert_eq!(h.hp, 100.0 + ESTUS_HEAL);
        for _ in 0..ESTUS_MAX + 2 {
            h.update(Controls { use_item: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
            run(&mut h, Controls::default(), ESTUS_TIME + 0.1, &col, &chr);
        }
        assert_eq!(h.estus.charges, 0);
        assert_eq!(h.hp, h.max_hp, "heals clamp to max");
        h.respawn([0.0; 3], 0.0);
        assert_eq!(h.estus, Estus::default());
    }

    #[test]
    fn running_jump_leaves_the_ground_and_lands() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        let sprint = Controls { mv: [0.0, 1.0], sprint: true, ..Default::default() };
        run(&mut h, sprint, 0.5, &col, &chr);
        assert_eq!(h.action, Action::Sprint);
        let z0 = h.body.pos[2];
        h.update(Controls { roll: true, ..sprint }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Jump);
        let mut peak = 0.0f32;
        for _ in 0..20 {
            h.update(sprint, 1.0 / 60.0, &col, &chr);
            peak = peak.max(h.body.pos[1]);
        }
        assert!(peak > 0.5 && !h.body.grounded, "peak {peak}");
        run(&mut h, sprint, 1.0, &col, &chr);
        assert!(h.body.grounded && h.action != Action::Jump, "{:?}", h.action);
        assert!(h.body.pos[2] - z0 > 4.0, "carried forward {:?}", h.body.pos);
        // Off a ledge: no ground where the clip lands, so the fall takes over.
        run(&mut h, sprint, 1.0, &col, &chr);
        h.update(Controls { roll: true, ..sprint }, 1.0 / 60.0, &col, &chr);
        assert_eq!(h.action, Action::Jump);
        let void = Collider::new(Vec::new(), 8.0);
        for _ in 0..((JUMP_LANDS + 0.1) * 60.0) as usize {
            h.update(sprint, 1.0 / 60.0, &void, &chr);
        }
        assert_eq!(h.action, Action::Fall, "falling on past the landing frame");
    }

    #[test]
    fn hurt_staggers_kills_and_respects_iframes() {
        let (chr, clips) = setup();
        let col = floor();
        let mut h = Hero::new([0.0, 0.0, 0.0], 0.0, clips);
        h.max_hp = 100.0;
        h.hp = 100.0;
        assert!(h.hurt(30.0));
        assert_eq!((h.action, h.hp), (Action::Hit, 70.0));
        run(&mut h, Controls::default(), 1.0, &col, &chr);
        assert_eq!(h.action, Action::Idle);
        h.update(Controls { mv: [0.0, 1.0], roll: true, ..Default::default() }, 1.0 / 60.0, &col, &chr);
        run(&mut h, Controls::default(), 0.2, &col, &chr);
        assert!(h.invulnerable() && !h.hurt(50.0), "roll i-frames");
        run(&mut h, Controls::default(), 1.0, &col, &chr);
        assert!(h.hurt(80.0) && h.dead());
        run(&mut h, Controls { mv: [0.0, 1.0], ..Default::default() }, 1.0, &col, &chr);
        assert!(h.dead() && h.dead_time > 0.9 && !h.hurt(10.0));
        h.respawn([5.0, 0.0, 5.0], 0.0);
        assert_eq!((h.action, h.hp), (Action::Idle, 100.0));
    }

    fn enemy() -> (Character, Npc) {
        let mut chr = chr_with(&[
            ("a00_0000", clip(2.0, 0.0)),
            ("a00_0200", clip(2.0, 2.0)),
            ("a00_0500", clip(1.0, 3.0)),
            ("a00_2000", clip(0.6, 0.0)),
            ("a00_2100", clip(2.6, 0.0)),
            ("a00_3000", clip(1.2, 0.3)),
            ("a00_3001", clip(1.2, 0.0)),
        ]);
        // 3001 has no attack window and must be ignored.
        chr.anims.taes.insert("a00".into(), tae::Tae { id: 0, references: Default::default(), files: Default::default(), loops: Default::default(), animations: vec![window(3000, 0.5, 0.7, 100)] });
        let stats = Stats { hp: 50.0, max_hp: 50.0, ..Default::default() };
        let npc = Npc::new(0, &mut chr, "c2500_0000", [0.0, 0.0, 0.0], std::f32::consts::PI, 0.0, stats, &[0]);
        (chr, npc)
    }

    fn tick(n: &mut Npc, target: Option<[f32; 3]>, secs: f32, col: &Collider, chr: &Character) {
        for _ in 0..(secs * 60.0) as usize {
            n.update(1.0 / 60.0, target, col, chr);
        }
    }

    #[test]
    fn an_enemy_slides_back_by_a_hits_push_less_its_resistance() {
        let col = floor();
        let push = |resist: f32, gravity: bool| {
            let (chr, mut n) = enemy();
            n.stats.knockback_resist = resist;
            n.gravity = gravity;
            n.knock_back([0.0, 1.0], 0.72, (0.03, 0.69));
            tick(&mut n, None, 1.0, &col, &chr);
            n.pos
        };
        let p = push(0.0, true);
        assert!((p[2] - 0.72).abs() < 0.03 && p[0].abs() < 1e-3, "{p:?}");
        assert!((push(50.0, true)[2] - 0.36).abs() < 0.03);
        // The Black Knight's 100 shrugs it off; a perched (gravity off) one stays put.
        assert_eq!(push(100.0, true), [0.0; 3]);
        assert_eq!(push(0.0, false), [0.0; 3]);
    }

    #[test]
    fn npc_clips_keep_windowed_attacks() {
        let (_, n) = enemy();
        assert_eq!(n.clips.attacks.len(), 1);
        assert!((n.clips.attacks[0].1 - (1.5 + 0.18)).abs() < 1e-3);
        assert!((n.clips.speed[0] - 1.0).abs() < 1e-3 && (n.clips.speed[1] - 3.0).abs() < 1e-3);
        assert!(n.facing.abs() < 1e-5, "msb yaw pi faces +Z");
    }

    /// A wall at z = 4.5 for x < 1.5 sits between NPC and target; the navmesh has a matching
    /// hole, so only the navmesh-guided NPC finds the gap.
    #[test]
    fn npc_paths_around_a_wall_with_the_navmesh() {
        let (chr, mut n0) = enemy();
        // The wall blocks sight; it hears the target instead.
        n0.stats.ear_dist = 10.0;
        let mut tris = vec![
            [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, -50.0]],
            [[50.0, 0.0, 50.0], [50.0, 0.0, -50.0], [-50.0, 0.0, 50.0]],
        ];
        tris.push([[-10.0, 0.0, 4.5], [1.5, 0.0, 4.5], [-10.0, 3.0, 4.5]]);
        tris.push([[1.5, 3.0, 4.5], [-10.0, 3.0, 4.5], [1.5, 0.0, 4.5]]);
        let col = Collider::new(tris, 8.0);
        let cells: Vec<(i32, i32)> = (-10..6).flat_map(|x| (-2..10).map(move |z| (x, z))).filter(|&(x, z)| !(z == 4 && x < 2)).collect();
        let nav = crate::nav::NavMesh::build(
            &cells
                .iter()
                .map(|&(x, z)| {
                    let (x, z) = (x as f32, z as f32);
                    (vec![[x, 0.0, z], [x + 1.0, 0.0, z], [x, 0.0, z + 1.0], [x + 1.0, 0.0, z + 1.0]], vec![[0, 2, 1], [3, 1, 2]])
                })
                .collect::<Vec<_>>(),
        );
        let target = [0.2, 0.0, 8.0];
        let reach = |n: &mut Npc| {
            for _ in 0..(20 * 60) {
                n.update(1.0 / 60.0, Some(target), &col, &chr);
                if n.judge.is_some() {
                    return true;
                }
            }
            false
        };
        let mut blind = n0.clone();
        assert!(!reach(&mut blind), "straight-line chase should be stuck at {:?}", blind.pos);
        assert!(blind.pos[2] < 4.5);
        let mut guided = n0;
        guided.nav = Some(std::sync::Arc::new(nav));
        assert!(reach(&mut guided), "guided NPC stuck at {:?}", guided.pos);
        assert!(guided.pos[2] > 4.5);
    }

    #[test]
    fn npc_aggroes_chases_attacks_and_returns_home() {
        let (chr, mut n) = enemy();
        let col = floor();
        tick(&mut n, Some([0.0, 0.0, 20.0]), 0.5, &col, &chr);
        assert_eq!(n.state, AiState::Idle, "out of range");
        let target = [6.0, 0.0, 8.0];
        tick(&mut n, Some(target), 0.1, &col, &chr);
        assert_eq!(n.state, AiState::Chase);
        let mut attacked = false;
        for _ in 0..600 {
            n.update(1.0 / 60.0, Some(target), &col, &chr);
            if n.judge == Some(100) {
                attacked = true;
                break;
            }
        }
        assert!(attacked, "{:?} at {:?}", n.state, n.pos);
        let dist = ((target[0] - n.pos[0]).powi(2) + (target[2] - n.pos[2]).powi(2)).sqrt();
        assert!(dist < 1.8, "attacked from {dist}");
        // Target gone: walk back home and settle.
        tick(&mut n, None, 15.0, &col, &chr);
        assert_eq!(n.state, AiState::Idle);
        assert!(n.pos[0].abs() < 0.6 && n.pos[2].abs() < 0.6, "{:?}", n.pos);
    }

    #[test]
    fn npc_friendly_until_hit_then_dies_and_resets() {
        let (chr, mut n) = enemy();
        let col = floor();
        n.stats.hostile = false;
        n.hostile0 = false;
        tick(&mut n, Some([0.0, 0.0, 3.0]), 0.5, &col, &chr);
        assert_eq!(n.state, AiState::Idle);
        assert!(!n.hurt(20.0));
        assert_eq!(n.state, AiState::Stagger);
        tick(&mut n, Some([0.0, 0.0, 3.0]), 0.7, &col, &chr);
        assert!(n.engaged());
        assert!(n.hurt(40.0) && n.dead());
        // No fade keys in its death clip: the body stays, as DS1's hollows.
        tick(&mut n, Some([0.0, 0.0, 3.0]), 6.0, &col, &chr);
        assert!(n.visible() && n.opacity == 1.0);
        n.reset();
        assert!(n.visible() && n.stats.hp == 50.0 && !n.stats.hostile && n.state == AiState::Idle);
    }

    #[test]
    fn npc_senses_use_sight_cone_line_of_sight_and_hearing() {
        let (chr, n0) = enemy();
        let mut n0 = n0;
        n0.stats.eye_dist = 10.0;
        n0.stats.eye_ang = std::f32::consts::FRAC_PI_2;
        n0.stats.ear_dist = 2.0;
        let col = floor();
        // Behind it (facing +Z) at 5 m: neither seen nor heard.
        let mut n = n0.clone();
        tick(&mut n, Some([0.0, 0.0, -5.0]), 0.5, &col, &chr);
        assert_eq!(n.state, AiState::Idle);
        // Heard when close, then it turns on the spot before walking.
        tick(&mut n, Some([0.0, 0.0, -1.9]), 1.0 / 60.0, &col, &chr);
        assert_eq!(n.state, AiState::Chase);
        let p = n.pos;
        tick(&mut n, Some([0.0, 0.0, -1.9]), 0.2, &col, &chr);
        assert_eq!(n.pos, p, "turns in place while facing away");
        // In front at 8 m: seen.
        let mut n = n0.clone();
        tick(&mut n, Some([1.0, 0.0, 8.0]), 0.1, &col, &chr);
        assert_eq!(n.state, AiState::Chase);
        // Same spot behind a wall: not seen.
        let mut tris = vec![
            [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, -50.0]],
            [[50.0, 0.0, 50.0], [50.0, 0.0, -50.0], [-50.0, 0.0, 50.0]],
        ];
        tris.push([[-5.0, 0.0, 4.0], [5.0, 0.0, 4.0], [-5.0, 4.0, 4.0]]);
        tris.push([[5.0, 4.0, 4.0], [-5.0, 4.0, 4.0], [5.0, 0.0, 4.0]]);
        let walled = Collider::new(tris, 8.0);
        let mut n = n0;
        tick(&mut n, Some([1.0, 0.0, 8.0]), 0.5, &walled, &chr);
        assert_eq!(n.state, AiState::Idle);
    }

    #[test]
    fn npc_leaves_stagger_at_the_tae_release_window() {
        let (mut chr, mut n) = enemy();
        chr.anims.taes.get_mut("a00").unwrap().animations.push(tae::Animation { id: 2000, events: vec![ev(0, 0.25, 0.6, 78)] });
        let col = floor();
        assert!(!n.hurt(10.0));
        tick(&mut n, Some([0.0, 0.0, 3.0]), 0.2, &col, &chr);
        assert_eq!(n.state, AiState::Stagger);
        tick(&mut n, Some([0.0, 0.0, 3.0]), 0.1, &col, &chr);
        assert_ne!(n.state, AiState::Stagger, "released at 0.25 s of the 0.6 s hit clip");
    }

    #[test]
    fn model_matrix_faces_travel_direction() {
        // Model-space forward (-Z) maps to world (sin yaw, cos yaw).
        let m = model_matrix([1.0, 2.0, 3.0], std::f32::consts::FRAC_PI_2);
        let f = flver::affine_dir(&m, [0.0, 0.0, -1.0]);
        assert!((f[0] - 1.0).abs() < 1e-5 && f[2].abs() < 1e-5, "{f:?}");
        assert_eq!(flver::affine_point(&m, [0.0; 3]), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn angle_wrapping() {
        assert!((wrap_angle(3.0 * std::f32::consts::PI) - std::f32::consts::PI).abs() < 1e-4 || (wrap_angle(3.0 * std::f32::consts::PI) + std::f32::consts::PI).abs() < 1e-4);
        assert!((wrap_angle(0.5) - 0.5).abs() < 1e-6);
    }
}

/// The sounds TAE clip `clip` plays in `(from, to]`: (sound type, id) of events 128/129 and
/// the player's voice (130: `c000044441` "voice-m-damage" when hurt, 44447 "voice-m-dead";
/// `voice` 1 for a woman's, one id up). Ids from 999999988 up are sounds every character
/// shares in `frpg_main`: the hurt thud (996, "damage1-3"), the Estus gulp (988), the
/// backstab's (991-998).
pub fn tae_sounds(chr: &Character, clip: usize, from: f32, to: f32, voice: i32) -> Vec<(i32, i32)> {
    let Some(ev) = chr.anims.clip_names.get(clip).and_then(|n| chr.anims.events(n)) else { return Vec::new() };
    ev.events
        .iter()
        .filter(|e| (128..=130).contains(&e.kind) && e.start > from && e.start <= to)
        .map(|e| (e.arg_i32(0), e.arg_i32(1) + if e.kind == 130 { voice } else { 0 }))
        .filter(|&(_, id)| id > 0)
        .collect()
}
