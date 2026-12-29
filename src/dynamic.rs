//! Dynamic bodies: breakable map objects.
//!
//! Objects whose ObjectParam row (row id = object model number, "o1130" -> 1130) has hp > 0
//! (barrels, crates, ...) break when the hero's swing hits them or the hero rolls into them.
//! As in DS1 an attack's object power (AtkParam atkObj) must exceed the object's defense:
//! barrels (0) and crates (3) break from any swing, sturdy walls (90, the Asylum wall to
//! Oscar) only from strong event attacks such as the rolling boulder, and objects with 999
//! (the Asylum courtyard floor) only through their events.
//! Breaking removes their collision at once and plays a rigid topple-and-crumble collapse
//! over [`BREAK_TIME`]: the object tips over its leading base edge, away from the hit, while
//! shrinking away. This is a visual approximation; the game's Havok fragment physics
//! (`oNNNN_1` broken models) is not simulated.
use crate::gameparam::GameParams;
use crate::map::ObjectPart;

pub const BREAK_TIME: f32 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BreakState {
    Intact,
    /// Seconds since breaking.
    Breaking(f32),
    Gone,
}

#[derive(Debug, Clone)]
pub struct Breakable {
    /// Index into `Scene::object_parts`.
    pub part: usize,
    pub name: String,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    pub hp: f32,
    /// ObjectParam defense: object attack at or below it does nothing.
    pub defense: f32,
    pub state: BreakState,
    /// Hero swing that last damaged it (one hit per swing).
    pub hit_by: u32,
    /// EMEVD SetObjectInvulnerability: blows do nothing until the script allows them (Anor
    /// Londo's 1511400 until Gwynevere is gone; 109 of the 120 uses are in Lost Izalith); the
    /// script's own RequestObjectDestruction still breaks it.
    pub invulnerable: bool,
    /// Horizontal unit direction it topples towards.
    dir: [f32; 2],
}

/// ObjectParam row of an object model name ("o1130" -> 1130).
pub fn object_param_id(model: &str) -> Option<i64> {
    model.strip_prefix('o')?.get(..4)?.parse().ok()
}

impl Breakable {
    pub fn new(part: usize, name: &str, lo: [f32; 3], hi: [f32; 3], hp: f32) -> Breakable {
        Breakable { part, name: name.to_string(), lo, hi, hp, defense: 0.0, state: BreakState::Intact, hit_by: 0, invulnerable: false, dir: [0.0, 1.0] }
    }

    /// Breakable objects of a scene (ObjectParam hp > 0).
    pub fn from_scene(parts: &[ObjectPart], gp: &GameParams) -> Vec<Breakable> {
        let v: Vec<Breakable> = parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let row = object_param_id(&p.model)?;
                let hp = gp.int("ObjectParam", row, "hp")?;
                let defense = gp.float("ObjectParam", row, "defense").unwrap_or(0.0);
                (hp > 0).then(|| Breakable { defense, ..Breakable::new(i, &p.name, p.lo, p.hi, hp as f32) })
            })
            .collect();
        crate::logln!("{} breakable objects of {}", v.len(), parts.len());
        v
    }

    pub fn intact(&self) -> bool {
        self.state == BreakState::Intact
    }

    /// Centre of the base.
    pub fn base(&self) -> [f32; 3] {
        [(self.lo[0] + self.hi[0]) * 0.5, self.lo[1], (self.lo[2] + self.hi[2]) * 0.5]
    }

    /// Horizontal radius of the bounding box.
    pub fn radius(&self) -> f32 {
        ((self.hi[0] - self.lo[0]).max(self.hi[2] - self.lo[2]) * 0.5).max(0.1)
    }

    pub fn height(&self) -> f32 {
        (self.hi[1] - self.lo[1]).max(0.1)
    }

    /// Applies an attack with object power `obj_atk` from a source at `from`; returns true when
    /// this breaks it. Only the power above the defense counts.
    pub fn damage(&mut self, obj_atk: f32, from: [f32; 3]) -> bool {
        if !self.intact() || obj_atk <= self.defense || self.invulnerable {
            return false;
        }
        self.hp -= obj_atk - self.defense;
        if self.hp > 0.0 {
            return false;
        }
        let b = self.base();
        let (dx, dz) = (b[0] - from[0], b[2] - from[2]);
        let l = (dx * dx + dz * dz).sqrt();
        self.dir = if l > 1e-4 { [dx / l, dz / l] } else { [0.0, 1.0] };
        self.state = BreakState::Breaking(0.0);
        crate::logln!("{} breaks", self.name);
        true
    }

    pub fn update(&mut self, dt: f32) {
        if let BreakState::Breaking(t) = self.state {
            let t = t + dt;
            self.state = if t >= BREAK_TIME { BreakState::Gone } else { BreakState::Breaking(t) };
        }
    }

    /// Current position of an original object vertex `p`.
    pub fn deform(&self, p: [f32; 3]) -> [f32; 3] {
        let s = match self.state {
            BreakState::Intact => return p,
            BreakState::Breaking(t) => (t / BREAK_TIME).clamp(0.0, 1.0),
            BreakState::Gone => {
                let b = self.base();
                return [b[0], b[1] - 100.0, b[2]];
            }
        };
        // Pivot on the leading base edge so the whole body stays above the floor.
        let b = self.base();
        let r = self.radius();
        let pivot = [b[0] + self.dir[0] * r, b[1], b[2] + self.dir[1] * r];
        let rel = [p[0] - pivot[0], p[1] - pivot[1], p[2] - pivot[2]];
        let along = rel[0] * self.dir[0] + rel[2] * self.dir[1];
        let side = [rel[0] - along * self.dir[0], rel[2] - along * self.dir[1]];
        let th = std::f32::consts::FRAC_PI_2 * s * s;
        let (sn, cs) = th.sin_cos();
        let a2 = along * cs + rel[1] * sn;
        let u2 = rel[1] * cs - along * sn;
        // Shrink away during the second half.
        let k = 1.0 - ((s - 0.5) * 2.0).clamp(0.0, 1.0).powi(2);
        [
            pivot[0] + (a2 * self.dir[0] + side[0]) * k,
            pivot[1] + u2 * k,
            pivot[2] + (a2 * self.dir[1] + side[1]) * k,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn barrel() -> Breakable {
        Breakable::new(0, "o1130_0000", [-0.4, 0.0, -0.4], [0.4, 1.0, 0.4], 1.0)
    }

    #[test]
    fn param_id_from_model_name() {
        assert_eq!(object_param_id("o1130"), Some(1130));
        assert_eq!(object_param_id("o1130_1"), Some(1130));
        assert_eq!(object_param_id("m1130"), None);
    }

    #[test]
    fn breaks_once_hp_is_gone_then_disappears() {
        let mut b = Breakable { hp: 50.0, ..barrel() };
        assert!(!b.damage(30.0, [0.0, 0.0, -2.0]));
        assert!(b.intact());
        assert!(b.damage(30.0, [0.0, 0.0, -2.0]));
        assert!(!b.damage(30.0, [0.0, 0.0, -2.0]), "breaks once");
        let mut held = Breakable { hp: 10.0, invulnerable: true, ..barrel() };
        assert!(!held.damage(500.0, [0.0, 0.0, -2.0]) && held.intact() && held.hp == 10.0, "a script made it invulnerable");
        held.invulnerable = false;
        assert!(held.damage(500.0, [0.0, 0.0, -2.0]));
        b.update(BREAK_TIME * 0.5);
        assert!(matches!(b.state, BreakState::Breaking(_)));
        b.update(BREAK_TIME);
        assert_eq!(b.state, BreakState::Gone);
    }

    #[test]
    fn only_object_attack_above_the_defense_breaks_it() {
        // The Asylum wall to Oscar: hp 1, defense 90.
        let mut wall = Breakable { defense: 90.0, ..barrel() };
        assert!(!wall.damage(80.0, [0.0, 0.0, -2.0]), "a sword swing bounces off");
        assert!(!wall.damage(90.0, [0.0, 0.0, -2.0]));
        assert!(wall.intact());
        assert!(wall.damage(100.0, [0.0, 0.0, -2.0]), "the boulder breaks it");
        // The courtyard floor (999) never breaks from attacks.
        let mut floor = Breakable { hp: 999.0, defense: 999.0, ..barrel() };
        assert!(!floor.damage(200.0, [0.0, 0.0, -2.0]));
        assert!(floor.intact());
    }

    #[test]
    fn collapse_topples_away_from_the_hit_and_stays_above_ground() {
        let mut b = barrel();
        let top = [0.0, 1.0, 0.0];
        assert_eq!(b.deform(top), top, "intact is identity");
        b.damage(10.0, [0.0, 0.0, -3.0]);
        assert!((b.deform(top)[1] - 1.0).abs() < 1e-5, "t=0 is identity");
        b.update(BREAK_TIME * 0.45);
        let mid = b.deform(top);
        assert!(mid[2] > 0.05, "tips towards +z (away from the hit): {mid:?}");
        for p in [[-0.4, 0.0, -0.4], [0.4, 1.0, 0.4], [0.4, 0.0, 0.4], [-0.4, 1.0, -0.4]] {
            assert!(b.deform(p)[1] > -1e-4, "{p:?} -> {:?} below floor", b.deform(p));
        }
        b.update(BREAK_TIME * 0.4);
        assert!(b.deform(top)[1] < 0.8, "falls over: {:?}", b.deform(top));
        b.update(BREAK_TIME);
        let gone = b.deform(top);
        assert_eq!(gone, b.deform([0.4, 0.0, 0.4]), "collapsed to a point");
    }
}
