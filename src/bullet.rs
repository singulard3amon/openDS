//! Bullets: what DS1 fires through BulletParam, reached from a BehaviorParam row whose
//! `refType` is 1. Sen's Fortress's arrow traps fire them from EMEVD `ShootBullet` (behaviour
//! 5070: bullet 1020, an arrow at 20 m/s doing AtkParam_Npc 5070's 200 physical damage).
//! Enemy archers and casters (TAE event kind 2) can reuse this later.
//!
//! The hero's spells are bullets too (MagicParam `refId` with `refCategory` 1): AtkParam_Pc
//! damage times the catalyst's Magic Adjust / 100 ([`by_id`]).
//!
//! Modelled: the start speed with its acceleration (for `accelTime`) clamped to the row's
//! min/max speed, gravity inside and beyond `dist`, the lifetime, the hit radius growing to
//! `hitRadiusMax` over `spreadTime`, homing (`homingAngle` degrees a second past
//! `homingBeginDist`), passing through what it hits (`isPenetrate`), stopping at the map unless
//! the row passes through it, several shots (`numShoot` spread by `shootAngle*`), and the
//! bullet it becomes where it hits (`HitBulletID`: Fireball's explosion, Lightning Spear's
//! sparks), sharing one hit list, and its SpEffects on what it hits (`spEffectId0..4`: the
//! Poison Throwing Knife's poison 3110, the Dung Pie's toxic 3120) with `spEffectIDForShooter`
//! on the thrower (the Dung Pie's own toxic 3121: "Turns enemy toxic, but also affects
//! player"). Not modelled: `FollowType`, shot intervals.

use crate::combat::Attack;
use crate::gameparam::GameParams;

/// A BulletParam row, read for flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Def {
    /// BulletParam row.
    pub id: i64,
    /// AtkParam_Npc `atkId_Bullet`.
    pub attack: Attack,
    /// m/s at launch, acceleration (m/s², inside `range`) and the speed limits.
    pub speed: f32,
    pub accel: f32,
    pub min_speed: f32,
    pub max_speed: f32,
    /// Downward acceleration (m/s²) inside `range` and beyond it.
    pub gravity: [f32; 2],
    /// m: where the "in range" values end.
    pub range: f32,
    /// s.
    pub life: f32,
    /// m.
    pub radius: f32,
    /// `isPenetrateMap`: flies through walls.
    pub through_map: bool,
    /// The FFX effect of the bullet in flight (`sfxId_Bullet`; 150002 is the trap arrow).
    pub sfx: i64,
    /// `lockShootLimitAng` (degrees): a shooter's target further than this off its facing
    /// isn't aimed at; the shot flies straight ahead.
    pub lock_angle: f32,
    /// Its attack (and its children's) is from AtkParam_Pc: one of the hero's spells.
    pub pc: bool,
    /// Its damage multiplier (the spell's Magic Adjust / 100), passed on to its children.
    pub scale: f32,
    /// `HitBulletID`: what it becomes where it hits (-1 nothing). `launchConditionType` 2 also
    /// on running out of life; a bullet that does no damage itself (a carrier, Fireball's
    /// 6000) always does.
    pub child: i64,
    pub child_on_expiry: bool,
    /// `numShoot`, the yaw of the first and the step between them (degrees) and the pitch
    /// (`shootAngleXZ`, up positive) and its step.
    pub count: u32,
    pub yaw: [f32; 2],
    pub pitch: [f32; 2],
    /// `isPenetrate`: flies on through what it hits (each once).
    pub penetrate: bool,
    /// `hitRadiusMax`, reached over `spreadTime` s.
    pub radius_max: f32,
    pub spread_time: f32,
    /// `homingAngle` (degrees a second) past `homingBeginDist` (m).
    pub homing: f32,
    pub homing_from: f32,
    /// `accelTime` (s): it accelerates only this long (0: all the way).
    pub accel_time: f32,
    /// The damage it looks like ([phys, magic, fire, lightning]): its own, or its child's for
    /// a carrier.
    pub look: [f32; 4],
    /// `spEffectIDForShooter`: put on whoever fires it (-1 none).
    pub shooter_effect: i64,
    /// `isHitBothTeam`: it hits enemies as well as the hero (never its shooter): Sen's trap
    /// arrows (1020) hit the serpent soldiers too.
    pub both_teams: bool,
}

/// The bullet behaviour `behavior` fires: BehaviorParam (refType 1) -> BulletParam -> its
/// AtkParam_Npc attack. None for behaviours that aren't bullets.
pub fn def(gp: &GameParams, behavior: i64) -> Option<Def> {
    if gp.int("BehaviorParam", behavior, "refType")? != 1 {
        return None;
    }
    by_id(gp, gp.int("BehaviorParam", behavior, "refId")?, false, 1.0)
}

/// BulletParam row `id`, its attack from AtkParam_Pc (`pc`, the hero's spells) or
/// AtkParam_Npc, every damage type times `scale`.
pub fn by_id(gp: &GameParams, id: i64, pc: bool, scale: f32) -> Option<Def> {
    if !gp.has("Bullet", id) {
        return None;
    }
    let f = |k: &str| gp.float("Bullet", id, k).unwrap_or(0.0);
    let table = if pc { "AtkParam_Pc" } else { "AtkParam_Npc" };
    let damage_of = |bullet: i64| {
        let atk = gp.int("Bullet", bullet, "atkId_Bullet").unwrap_or(0);
        let mut a = crate::combat::attack_values(gp, table, atk);
        a.phys *= scale;
        a.elem = a.elem.map(|x| x * scale);
        a
    };
    let mut attack = damage_of(id);
    attack.radius = f("hitRadius").max(0.01);
    attack.effects.extend(crate::speffect::ids_of(gp, "Bullet", id, &["spEffectId0", "spEffectId1", "spEffectId2", "spEffectId3", "spEffectId4"]));
    let child = gp.int("Bullet", id, "HitBulletID").filter(|&c| c > 0 && c != id && gp.has("Bullet", c)).unwrap_or(-1);
    let profile = |a: &crate::combat::Attack| [a.phys, a.elem[0], a.elem[1], a.elem[2]];
    let mut look = profile(&attack);
    if look.iter().all(|&x| x <= 0.0) && child > 0 {
        look = profile(&damage_of(child));
    }
    let speed = f("initVellocity");
    let (lo, hi) = (f("minVellocity"), f("maxVellocity"));
    let i = |k: &str| gp.int("Bullet", id, k).unwrap_or(0);
    Some(Def {
        id,
        attack,
        speed,
        accel: f("accelInRange"),
        min_speed: if lo > 0.0 { lo.min(speed) } else { 0.0 },
        max_speed: if hi > 0.0 { hi.max(speed) } else { f32::MAX },
        gravity: [f("gravityInRange"), f("gravityOutRange")],
        range: f("dist"),
        life: f("life").max(0.1),
        radius: f("hitRadius").max(0.01),
        through_map: gp.int("Bullet", id, "isPenetrateMap").unwrap_or(0) != 0,
        sfx: gp.int("Bullet", id, "sfxId_Bullet").unwrap_or(-1),
        lock_angle: f("lockShootLimitAng"),
        pc,
        scale,
        child,
        child_on_expiry: i("launchConditionType") == 2,
        count: i("numShoot").clamp(1, 32) as u32,
        yaw: [f("shootAngle"), f("shootAngleInterval")],
        pitch: [f("shootAngleXZ"), f("shootAngleXInterval")],
        penetrate: i("isPenetrate") != 0,
        radius_max: f("hitRadiusMax"),
        spread_time: f("spreadTime"),
        homing: f("homingAngle"),
        homing_from: f("homingBeginDist"),
        accel_time: f("accelTime"),
        look,
        shooter_effect: gp.int("Bullet", id, "spEffectIDForShooter").filter(|&s| s > 0).unwrap_or(-1),
        both_teams: gp.int("Bullet", id, "isHitBothTeam") == Some(1),
    })
}

/// Who a bullet homes in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Hero,
    Npc(usize),
}

/// `dir` turned by `yaw` about the vertical and raised by `pitch` (degrees).
pub fn turn(dir: [f32; 3], yaw: f32, pitch: f32) -> [f32; 3] {
    let h = (dir[0] * dir[0] + dir[2] * dir[2]).sqrt();
    let heading = if h > 1e-6 { dir[0].atan2(dir[2]) } else { 0.0 };
    let elev = dir[1].atan2(h) + pitch.to_radians();
    let heading = heading + yaw.to_radians();
    [heading.sin() * elev.cos(), elev.sin(), heading.cos() * elev.cos()]
}

/// Every shot of a launch (`numShoot`), spread about `dir` by the row's angles; `spread_pitch`
/// adds its pitch too (shots not aimed at a target, and children).
pub fn volley(def: &Def, pos: [f32; 3], dir: [f32; 3], owner: i64, spread_pitch: bool) -> Vec<Bullet> {
    let mid = (def.count as f32 - 1.0) / 2.0;
    (0..def.count)
        .map(|k| {
            let o = k as f32 - mid;
            let pitch = if spread_pitch { def.pitch[0] + o * def.pitch[1] } else { 0.0 };
            Bullet::new(def.clone(), pos, turn(dir, def.yaw[0] + o * def.yaw[1], pitch), owner)
        })
        .collect()
}

/// Direction of a shot from `from` by a shooter facing `facing` (radians, forward = (sin, cos)
/// in XZ) at a target point: straight at it when it lies within `lock_angle` degrees of the
/// facing (in XZ), else straight ahead, level.
pub fn aim_at(from: [f32; 3], facing: f32, target: Option<[f32; 3]>, lock_angle: f32) -> [f32; 3] {
    let ahead = [facing.sin(), 0.0, facing.cos()];
    let Some(t) = target else { return ahead };
    let d = [t[0] - from[0], t[1] - from[1], t[2] - from[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if l < 1e-3 {
        return ahead;
    }
    let off = crate::actor::wrap_angle(d[0].atan2(d[2]) - facing).abs().to_degrees();
    if off > lock_angle {
        return ahead;
    }
    d.map(|x| x / l)
}

/// Direction of a shot fired with `angles` (degrees, applied as an MSB part's rotation) from a
/// dummy whose model-space forward is `local`. Sen's arrow slits (o5510) point their dummy 101
/// down model -Z, and the scripts pass each slit's own MSB yaw: the shot crosses its plate.
pub fn aim(angles: [f32; 3], local: [f32; 3]) -> [f32; 3] {
    let d = crate::map::apply(&crate::map::rotation(angles), local);
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if l > 1e-6 { d.map(|x| x / l) } else { [0.0, 0.0, -1.0] }
}

/// A bullet in flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Bullet {
    pub def: Def,
    pub pos: [f32; 3],
    /// Unit direction of travel at launch.
    pub dir: [f32; 3],
    pub speed: f32,
    /// Fall speed gained from gravity (m/s, downwards).
    pub fall: f32,
    pub age: f32,
    pub travelled: f32,
    /// Who fired it (an entity id).
    pub owner: i64,
    /// Spent: it hit something or ran out of life.
    pub done: bool,
    /// The hero's (a spell): it hits enemies, not him.
    pub from_hero: bool,
    /// Who it has hit (NPC indices, and the hero), shared with what it becomes.
    pub hit: Vec<usize>,
    pub hit_hero: bool,
    /// What it homes in on.
    pub target: Option<Target>,
    /// Generations of `HitBulletID` before it (a chain stops at [`MAX_DEPTH`]).
    pub depth: u8,
}

/// The longest `HitBulletID` chain followed (Lightning Spear's sparks go 9010..9050).
pub const MAX_DEPTH: u8 = 6;

impl Bullet {
    pub fn new(def: Def, pos: [f32; 3], dir: [f32; 3], owner: i64) -> Bullet {
        let speed = def.speed;
        Bullet { def, pos, dir, speed, fall: 0.0, age: 0.0, travelled: 0.0, owner, done: false, from_hero: false, hit: Vec::new(), hit_hero: false, target: None, depth: 0 }
    }

    /// Hit radius now: `hitRadius` growing to `hitRadiusMax` over `spreadTime`.
    pub fn radius(&self) -> f32 {
        let d = &self.def;
        if d.radius_max > d.radius && d.spread_time > 0.0 {
            d.radius + (d.radius_max - d.radius) * (self.age / d.spread_time).min(1.0)
        } else {
            d.radius
        }
    }

    /// Turns towards `at` by at most `homingAngle` x `dt` once past `homingBeginDist`.
    pub fn home(&mut self, at: [f32; 3], dt: f32) {
        if self.def.homing <= 0.0 || self.travelled < self.def.homing_from {
            return;
        }
        let d = [at[0] - self.pos[0], at[1] - self.pos[1], at[2] - self.pos[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if l < 1e-3 {
            return;
        }
        let want = d.map(|x| x / l);
        let cos = (self.dir[0] * want[0] + self.dir[1] * want[1] + self.dir[2] * want[2]).clamp(-1.0, 1.0);
        let angle = cos.acos();
        let step = (self.def.homing * dt).to_radians();
        if angle <= step {
            self.dir = want;
            return;
        }
        // Slerp `dir` towards `want` by `step`.
        let k = step / angle;
        let v = [0, 1, 2].map(|i| self.dir[i] * (1.0 - k) + want[i] * k);
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if n > 1e-6 {
            self.dir = v.map(|x| x / n);
        }
    }

    /// Does no damage itself but becomes its child where it ends (Fireball's 6000).
    pub fn carrier(&self) -> bool {
        let a = &self.def.attack;
        self.def.child > 0 && a.phys <= 0.0 && a.elem.iter().all(|&x| x <= 0.0)
    }

    /// What it becomes at its end (`HitBulletID`), if anything: on a hit, or on running out of
    /// life when it does no damage itself or its row says so.
    pub fn children(&self, gp: &GameParams, struck: bool) -> Vec<Bullet> {
        let d = &self.def;
        if d.child <= 0 || self.depth >= MAX_DEPTH || !(struck || self.carrier() || d.child_on_expiry) {
            return Vec::new();
        }
        let Some(c) = by_id(gp, d.child, d.pc, d.scale) else { return Vec::new() };
        let h = (self.dir[0] * self.dir[0] + self.dir[2] * self.dir[2]).sqrt();
        let level = if h > 1e-6 { [self.dir[0] / h, 0.0, self.dir[2] / h] } else { [0.0, 0.0, 1.0] };
        volley(&c, self.pos, level, self.owner, true)
            .into_iter()
            .map(|mut b| {
                (b.from_hero, b.hit, b.hit_hero, b.target, b.depth) = (self.from_hero, self.hit.clone(), self.hit_hero, self.target, self.depth + 1);
                b
            })
            .collect()
    }

    /// Velocity now (m/s).
    pub fn velocity(&self) -> [f32; 3] {
        [self.dir[0] * self.speed, self.dir[1] * self.speed - self.fall, self.dir[2] * self.speed]
    }

    /// Moves it on by `dt`; returns the segment it swept (from, to).
    pub fn advance(&mut self, dt: f32) -> ([f32; 3], [f32; 3]) {
        let from = self.pos;
        let inside = self.travelled < self.def.range;
        if inside && (self.def.accel_time <= 0.0 || self.age < self.def.accel_time) {
            self.speed = (self.speed + self.def.accel * dt).clamp(self.def.min_speed, self.def.max_speed);
        }
        self.fall += self.def.gravity[if inside { 0 } else { 1 }] * dt;
        let v = self.velocity();
        let to = [from[0] + v[0] * dt, from[1] + v[1] * dt, from[2] + v[2] * dt];
        self.travelled += ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2) + (to[2] - from[2]).powi(2)).sqrt();
        self.pos = to;
        self.age += dt;
        if self.age >= self.def.life {
            self.done = true;
        }
        (from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shots_aim_only_at_targets_within_their_lock_angle() {
        let from = [0.0, 2.0, 0.0];
        // Facing +z: a target ahead and up is aimed at.
        let d = aim_at(from, 0.0, Some([0.0, 2.0 + 3.0, 4.0]), 45.0);
        assert!((d[1] - 0.6).abs() < 1e-4 && (d[2] - 0.8).abs() < 1e-4, "{d:?}");
        // 30 degrees off: still aimed; 60 off: straight ahead, level.
        let s = 30f32.to_radians();
        let d = aim_at(from, 0.0, Some([s.sin() * 5.0, 2.0, s.cos() * 5.0]), 45.0);
        assert!((d[0] - s.sin()).abs() < 1e-4, "{d:?}");
        let s = 60f32.to_radians();
        assert_eq!(aim_at(from, 0.0, Some([s.sin() * 5.0, 3.0, s.cos() * 5.0]), 45.0), [0.0, 0.0, 1.0]);
        // Behind: straight ahead.
        assert_eq!(aim_at(from, 0.0, Some([0.0, 2.0, -5.0]), 45.0), [0.0, 0.0, 1.0]);
        assert_eq!(aim_at(from, 0.0, None, 45.0), [0.0, 0.0, 1.0]);
    }

    fn arrow() -> Def {
        Def {
            id: 1020,
            attack: crate::combat::Attack { phys: 200.0, ..crate::combat::npc_attack_values(&GameParams::default(), 0) },
            speed: 20.0,
            accel: 0.0,
            min_speed: 20.0,
            max_speed: 40.0,
            gravity: [0.0, 10.0],
            range: 100.0,
            life: 6.0,
            radius: 0.1,
            through_map: false,
            sfx: 150002,
            lock_angle: 45.0,
            pc: false,
            scale: 1.0,
            child: -1,
            child_on_expiry: false,
            count: 1,
            yaw: [0.0; 2],
            pitch: [0.0; 2],
            penetrate: false,
            radius_max: 0.0,
            spread_time: 0.0,
            homing: 0.0,
            homing_from: 0.0,
            accel_time: 0.0,
            look: [200.0, 0.0, 0.0, 0.0],
            shooter_effect: -1,
            both_teams: false,
        }
    }

    #[test]
    fn an_arrow_flies_straight_at_its_speed_and_drops_past_its_range() {
        let mut b = Bullet::new(arrow(), [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], 1);
        let (from, to) = b.advance(0.5);
        assert_eq!(from, [0.0, 1.0, 0.0]);
        assert!((to[2] + 10.0).abs() < 1e-4 && (to[1] - 1.0).abs() < 1e-6, "10 m straight on: {to:?}");
        for _ in 0..19 {
            b.advance(0.5);
        }
        assert!(b.travelled >= 100.0 && b.pos[1] < 1.0, "past 100 m it falls: {:?}", b.pos);
        b.advance(1.0);
        assert!(b.done, "6 s of life");
    }

    #[test]
    fn a_shot_turns_with_its_firing_angle() {
        let f = aim([0.0, 90.0, 0.0], [0.0, 0.0, -1.0]);
        assert!((f[0] + 1.0).abs() < 1e-5 && f[2].abs() < 1e-5, "yaw 90 sends model -Z along -X: {f:?}");
        let f = aim([0.0, 270.0, 0.0], [0.0, 0.0, -1.0]);
        assert!((f[0] - 1.0).abs() < 1e-5, "270 along +X: {f:?}");
        let f = aim([0.0, 180.0, 0.0], [0.0, 0.0, -0.11]);
        assert!((f[2] - 1.0).abs() < 1e-5, "unit length; 180 along +Z: {f:?}");
    }
}
