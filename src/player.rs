//! Character body: movement, gravity, jumping, slopes, falls, ladders, collision.
//! No rendering/SDL dependencies.
use crate::collide::{Collider, WALKABLE_NY};
use crate::math::dir_from_angles;

pub const RADIUS: f32 = 0.4;
pub const EYE: f32 = 1.6;
const STEP: f32 = 0.6;
const SNAP: f32 = 0.35;
/// How far from its centre the body's feet find floor its centre ray misses (m). The body is a
/// capsule (radius 0.4, NpcParam hitRadius), so DS1's hero stands across cracks a ray slips
/// through: where the Depths open into Blighttown the two maps' floors are 0.18 m apart.
const FOOT: f32 = 0.25;
/// How far above the feet such floor may be (m): level ground across a crack, not a step up.
const FOOT_RISE: f32 = 0.1;
/// How far past a steep strip [`Player::move_by`] looks for the walkable top of a step.
const STEP_AHEAD: f32 = 0.5;
const GRAVITY: f32 = 22.0;
const JUMP_V: f32 = 6.5;
const WALK: f32 = 3.5;
const RUN: f32 = 7.0;
const TURN: f32 = 2.6;
const SLIDE: f32 = 6.0;
/// Ladder speed: a00_7011/7012 each climb one 0.5 m rung in 0.4 s.
const CLIMB: f32 = 1.25;
const GRAB: f32 = 0.8;
pub const FALL_SAFE: f32 = 6.0;
pub const FALL_LETHAL: f32 = 16.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct Input {
    /// x = strafe right, y = forward, each in -1..1
    pub mv: [f32; 2],
    /// x = turn right, y = look up, each in -1..1 (scaled by dt)
    pub look: [f32; 2],
    pub jump: bool,
    pub run: bool,
}

#[derive(Debug, Clone)]
pub struct Player {
    pub pos: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub vy: f32,
    pub grounded: bool,
    /// Highest point since last standing on walkable ground.
    pub fall_from: f32,
    landed: Option<f32>,
    /// Index of the ladder being climbed.
    pub climbing: Option<usize>,
    /// Knocked along (m/s, XZ) on top of the body's own movement, how long it holds full speed
    /// (s) and how fast it then dies away on the ground (m/s²); see [`Player::knock`].
    pub knocked: [f32; 2],
    knock_hold: f32,
    knock_slow: f32,
}

/// The velocity of a push of `dist` metres along `dir` (XZ) that holds full speed for
/// `time.0` s and then slows evenly to a stop over `time.1` s, with that slowing (m/s²;
/// infinite when it stops at once). None for no push.
pub fn knock_velocity(dir: [f32; 2], dist: f32, time: (f32, f32)) -> Option<([f32; 2], f32)> {
    let l = dir[0].hypot(dir[1]);
    let span = time.0.max(0.0) + time.1.max(0.0) / 2.0;
    if l < 1e-4 || dist <= 0.0 || span <= 0.0 {
        return None;
    }
    let v = dist / span;
    Some(([dir[0] / l * v, dir[1] / l * v], if time.1 > 0.0 { v / time.1 } else { f32::INFINITY }))
}

/// One step of a push (see [`knock_velocity`]): full speed while `hold` lasts, then slowing by
/// `slow`. Returns how far it carries over `dt` (exactly, so the whole push covers its
/// distance) and updates the velocity and hold.
pub fn knock_step(v: &mut [f32; 2], hold: &mut f32, slow: f32, dt: f32) -> [f32; 2] {
    let s = v[0].hypot(v[1]);
    if s <= 0.0 {
        return [0.0; 2];
    }
    let held = hold.clamp(0.0, dt);
    *hold -= held;
    let rest = dt - held;
    let (slid, s1) = if rest <= 0.0 {
        (0.0, s)
    } else if slow.is_infinite() {
        (0.0, 0.0)
    } else {
        let t = rest.min(s / slow);
        (s * t - slow * t * t / 2.0, (s - slow * t).max(0.0))
    };
    let along = (s * held + slid) / s;
    let d = [v[0] * along, v[1] * along];
    *v = if s1 > 0.0 { [v[0] / s * s1, v[1] / s * s1] } else { [0.0; 2] };
    d
}

impl Player {
    pub fn new(pos: [f32; 3]) -> Player {
        Player { pos, yaw: 0.0, pitch: 0.0, vy: 0.0, grounded: false, fall_from: pos[1], landed: None, climbing: None, knocked: [0.0; 2], knock_hold: 0.0, knock_slow: 0.0 }
    }

    /// Pushes the body `dist` metres along `dir` (XZ) over the ground: full speed for `time.0`
    /// s, then slowing evenly to rest over `time.1` s (see [`knock_velocity`]). In the air it
    /// slows only a quarter as fast, so a push at a walkway's edge throws the body off (Sen's
    /// blades). A new body (any warp) starts unpushed.
    pub fn knock(&mut self, dir: [f32; 2], dist: f32, time: (f32, f32)) {
        if let Some((v, slow)) = knock_velocity(dir, dist, time) {
            self.knocked = v;
            self.knock_hold = time.0.max(0.0);
            self.knock_slow = slow;
        }
    }

    pub fn eye(&self) -> [f32; 3] {
        [self.pos[0], self.pos[1] + EYE, self.pos[2]]
    }

    pub fn view_dir(&self) -> [f32; 3] {
        dir_from_angles(self.yaw, self.pitch)
    }

    pub fn step(&mut self, input: Input, dt: f32, col: &Collider) {
        let dt = dt.clamp(0.0, 0.1);
        self.yaw += input.look[0] * TURN * dt;
        self.pitch = (self.pitch + input.look[1] * TURN * dt).clamp(-1.4, 1.4);

        let (s, c) = self.yaw.sin_cos();
        let (fwd, right) = ([s, c], [c, -s]);
        let speed = if input.run { RUN } else { WALK };
        let m = input.mv;
        let len = (m[0] * m[0] + m[1] * m[1]).sqrt().min(1.0);
        let mut d = [0.0, 0.0];
        if len > 0.01 {
            let n = (m[0] * m[0] + m[1] * m[1]).sqrt();
            let (mx, my) = (m[0] / n * len, m[1] / n * len);
            d = [(fwd[0] * my + right[0] * mx) * speed * dt, (fwd[1] * my + right[1] * mx) * speed * dt];
        }
        self.move_by(d, input.jump, dt, col);
    }

    /// Moves horizontally by `d` (world XZ metres) with wall sliding, then applies gravity,
    /// optional jump and ground snapping. Shared by the first-person walker and the
    /// third-person character controller.
    pub fn move_by(&mut self, d: [f32; 2], jump: bool, dt: f32, col: &Collider) {
        let dt = dt.clamp(0.0, 0.1);
        let from_y = self.pos[1];
        let slow = self.knock_slow * if self.grounded { 1.0 } else { 0.25 };
        let k = knock_step(&mut self.knocked, &mut self.knock_hold, slow, dt);
        let d = [d[0] + k[0], d[1] + k[1]];
        if d[0] != 0.0 || d[1] != 0.0 {
            self.pos = col.slide(self.pos, d, RADIUS);
        }
        // Walking into a short steep strip (stair risers modelled as ~50 degree ramps) with
        // walkable ground just beyond it, no higher than a step: climb it like a step.
        let was_grounded = self.grounded;
        let step_up = |pos: [f32; 3]| -> bool {
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if !was_grounded || len < 1e-6 {
                return false;
            }
            let ahead = [pos[0] + d[0] / len * STEP_AHEAD, pos[2] + d[1] / len * STEP_AHEAD];
            col.ground_hit(ahead[0], ahead[1], from_y + STEP, STEP * 2.0).is_some_and(|(g, n)| n[1] >= WALKABLE_NY && g - from_y <= STEP && g >= from_y - SNAP)
        };

        if self.grounded && jump {
            self.vy = JUMP_V;
            self.grounded = false;
        }
        self.vy -= GRAVITY * dt;
        let new_y = self.pos[1] + self.vy * dt;
        let probe_from = self.pos[1].max(new_y) + STEP;
        let mut ground = col.ground_hit(self.pos[0], self.pos[2], probe_from, 1000.0);
        let lower = if self.grounded { new_y.min(self.pos[1] - SNAP) } else { new_y };
        if self.grounded && self.vy <= 0.0 && !ground.is_some_and(|(g, _)| g >= lower) {
            // Standing, the centre ray finds no floor to stay on: walkable floor under the feet,
            // level with them (a crack, not a ledge above or a drop below), holds the body.
            let top = self.pos[1] + FOOT_RISE;
            for k in 0..8 {
                let (s, co) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                let under = col.ground_hit(self.pos[0] + FOOT * co, self.pos[2] + FOOT * s, top, top - lower);
                if let Some((g, n)) = under.filter(|(g, n)| n[1] >= WALKABLE_NY && *g >= lower) {
                    if !ground.is_some_and(|(h, _)| h >= lower && h >= g) {
                        ground = Some((g, n));
                    }
                }
            }
        }
        match ground {
            Some((g, n)) if self.vy <= 0.0 && g >= lower && n[1] >= WALKABLE_NY => {
                if !self.grounded && self.fall_from - g > 0.01 {
                    self.landed = Some(self.fall_from - g);
                }
                self.pos[1] = g;
                self.vy = 0.0;
                self.grounded = true;
            }
            Some((g, _)) if self.vy <= 0.0 && g >= lower && step_up(self.pos) => {
                self.pos[1] = g;
                self.vy = 0.0;
                self.grounded = true;
            }
            Some((g, n)) if self.vy <= 0.0 && g >= lower => {
                // Too steep to stand on: slide down-slope; sliding never causes fall damage.
                self.pos[1] = g;
                self.vy = 0.0;
                self.grounded = false;
                let h = (n[0] * n[0] + n[2] * n[2]).sqrt();
                if h > 1e-4 {
                    let s = SLIDE * dt / h;
                    self.pos = col.slide(self.pos, [n[0] * s, n[2] * s], RADIUS);
                    if let Some(g2) = col.ground(self.pos[0], self.pos[2], self.pos[1] + 0.05, 2.0) {
                        self.pos[1] = g2;
                    }
                }
                self.fall_from = self.pos[1];
            }
            _ => {
                self.pos[1] = new_y;
                self.grounded = false;
            }
        }
        self.fall_from = if self.grounded { self.pos[1] } else { self.fall_from.max(self.pos[1]) };
    }

    /// Height of the last landing (fall start minus landing point), consumed once.
    pub fn take_landing(&mut self) -> Option<f32> {
        self.landed.take()
    }

    /// Starts climbing a ladder whose bottom or top is within reach. Returns its index.
    pub fn try_grab(&mut self, ladders: &[Ladder]) -> Option<usize> {
        if self.climbing.is_some() {
            return self.climbing;
        }
        let near = |p: [f32; 3]| {
            let (dx, dz) = (self.pos[0] - p[0], self.pos[2] - p[2]);
            dx * dx + dz * dz < GRAB * GRAB && (self.pos[1] - p[1]).abs() < 0.6
        };
        let i = ladders.iter().position(|l| near(l.base) || near(l.top))?;
        let l = &ladders[i];
        self.climbing = Some(i);
        self.pos = [l.base[0], self.pos[1].clamp(l.base[1], l.top()), l.base[2]];
        self.yaw = l.yaw;
        self.vy = 0.0;
        self.grounded = false;
        Some(i)
    }

    /// Climbs the grabbed ladder: `up` in -1..1. Leaves at the top (stepping forward onto
    /// the landing) or at the bottom. Returns false when no longer climbing.
    pub fn climb(&mut self, up: f32, dt: f32, ladders: &[Ladder]) -> bool {
        let Some(l) = self.climbing.and_then(|i| ladders.get(i)) else {
            self.climbing = None;
            return false;
        };
        self.pos[1] += up.clamp(-1.0, 1.0) * CLIMB * dt.clamp(0.0, 0.1);
        if self.pos[1] >= l.top() {
            self.pos = l.top;
            self.climbing = None;
        } else if self.pos[1] <= l.base[1] && up < 0.0 {
            self.pos[1] = l.base[1];
            self.climbing = None;
        }
        self.fall_from = self.pos[1];
        if self.climbing.is_none() {
            self.grounded = true;
        }
        self.climbing.is_some()
    }
}

/// One climbable side of a ladder: bottom mount point (where the climber stands), top
/// landing point (where the climber steps off / mounts from above), and the yaw the climber
/// faces (towards the ladder).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ladder {
    pub base: [f32; 3],
    pub top: [f32; 3],
    pub yaw: f32,
}

impl Ladder {
    pub fn top(&self) -> f32 {
        self.top[1]
    }
}

/// DS1-style fall damage as a fraction of max HP: none up to [`FALL_SAFE`] metres,
/// rising linearly, and lethal from [`FALL_LETHAL`] metres.
pub fn fall_damage(drop: f32, max_hp: f32) -> f32 {
    if drop <= FALL_SAFE {
        0.0
    } else if drop >= FALL_LETHAL {
        max_hp
    } else {
        max_hp * (drop - FALL_SAFE) / (FALL_LETHAL - FALL_SAFE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor() -> Collider {
        Collider::new(
            vec![
                [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, -50.0]],
                [[50.0, 0.0, 50.0], [50.0, 0.0, -50.0], [-50.0, 0.0, 50.0]],
            ],
            8.0,
        )
    }

    fn run(p: &mut Player, i: Input, secs: f32, c: &Collider) {
        for _ in 0..(secs * 60.0) as usize {
            p.step(i, 1.0 / 60.0, c);
        }
    }

    /// Two floors 0.18 m apart (x < 0 and x > 0.18), a beam 3 m up over the second.
    fn cracked() -> Collider {
        let quad = |x0: f32, x1: f32, y: f32| [[[x0, y, -5.0], [x0, y, 5.0], [x1, y, -5.0]], [[x1, y, 5.0], [x1, y, -5.0], [x0, y, 5.0]]];
        Collider::new([quad(-10.0, 0.0, 0.0), quad(0.18, 10.0, 0.0), quad(3.0, 3.3, 3.0)].concat(), 4.0)
    }

    #[test]
    fn the_feet_stand_across_a_crack_but_not_over_a_ledge_or_onto_a_beam() {
        let c = cracked();
        let settle = |p: &mut Player| {
            for _ in 0..30 {
                p.move_by([0.0; 2], false, 1.0 / 30.0, &c);
            }
        };
        let mut p = Player::new([-0.3, 0.0, 0.0]);
        settle(&mut p);
        p.move_by([0.39, 0.0], false, 1.0 / 30.0, &c);
        settle(&mut p);
        assert!(p.grounded && p.pos[1].abs() < 1e-3, "standing over the crack at x 0.09: {p:?}");
        // Off the far edge (x 10) the feet don't hold: the body falls.
        let mut p = Player::new([9.7, 0.0, 0.0]);
        settle(&mut p);
        p.move_by([0.6, 0.0], false, 1.0 / 30.0, &c);
        settle(&mut p);
        assert!(p.pos[1] < -1.0, "falls past the edge: {p:?}");
        // Nor do they lift it onto the beam (x 3-3.3, 3 m up) from beside it.
        let mut p = Player::new([2.8, 0.0, 0.0]);
        settle(&mut p);
        assert!(p.pos[1].abs() < 1e-3, "stays on the floor: {p:?}");
    }

    #[test]
    fn a_knock_holds_full_speed_then_slows_to_cover_its_distance() {
        // DS1's large hit: 1.8 m, full speed 0.05 s, then slowing over 1.0 s.
        let (mut v, slow) = knock_velocity([0.0, 2.0], 1.8, (0.05, 1.0)).unwrap();
        let mut hold = 0.05;
        let (mut z, mut t) = (0.0, 0.0);
        let mut at_half = 0.0;
        while v != [0.0; 2] {
            z += knock_step(&mut v, &mut hold, slow, 1.0 / 30.0)[1];
            t += 1.0 / 30.0;
            if (t - 0.5f32).abs() < 0.01 {
                at_half = z;
            }
        }
        assert!((z - 1.8).abs() < 1e-3 && (t - 1.05).abs() < 0.04, "{z} m in {t} s");
        assert!(at_half > 1.0 && at_half < 1.6, "still sliding at 0.5 s: {at_half}");
        // A strike: 0.1 s at full speed, then it stops at once.
        let (mut v, slow) = knock_velocity([1.0, 0.0], 1.0, (0.1, 0.0)).unwrap();
        let mut hold = 0.1;
        let x: f32 = (0..6).map(|_| knock_step(&mut v, &mut hold, slow, 1.0 / 30.0)[0]).sum();
        assert!((x - 1.0).abs() < 1e-3 && v == [0.0; 2], "{x}");
        assert!(knock_velocity([0.0, 0.0], 1.0, (0.1, 0.1)).is_none() && knock_velocity([1.0, 0.0], 1.0, (0.0, 0.0)).is_none());
    }

    #[test]
    fn a_knock_slides_its_distance_over_the_ground_and_carries_on_off_an_edge() {
        let c = floor();
        let mut p = Player::new([0.0, 0.0, 0.0]);
        p.move_by([0.0; 2], false, 1.0 / 30.0, &c);
        p.knock([3.0, 4.0], 1.8, (0.0, 0.35));
        for _ in 0..30 {
            p.move_by([0.0; 2], false, 1.0 / 30.0, &c);
        }
        let moved = p.pos[0].hypot(p.pos[2]);
        assert!((moved - 1.8).abs() < 0.15 && (p.pos[2] / p.pos[0] - 4.0 / 3.0).abs() < 1e-3, "1.8 m along (3, 4): {:?}", p.pos);
        assert_eq!(p.knocked, [0.0; 2], "and comes to rest");
        // Off an edge (the floor ends at x 50) the push keeps going through the air.
        let mut p = Player::new([49.5, 0.0, 0.0]);
        p.move_by([0.0; 2], false, 1.0 / 30.0, &c);
        p.knock([1.0, 0.0], 1.8, (0.0, 0.35));
        for _ in 0..30 {
            p.move_by([0.0; 2], false, 1.0 / 30.0, &c);
        }
        assert!(p.pos[0] > 49.5 + 2.5 && p.pos[1] < -1.0, "thrown on past the edge: {:?}", p.pos);
        assert!(Player::new([0.0; 3]).knocked == [0.0; 2], "a new body (a warp) isn't pushed");
    }

    #[test]
    fn falls_and_lands() {
        let c = floor();
        let mut p = Player::new([0.0, 5.0, 0.0]);
        run(&mut p, Input::default(), 2.0, &c);
        assert!(p.grounded && p.pos[1].abs() < 1e-3, "{p:?}");
        let d = p.take_landing().expect("landing reported");
        assert!((d - 5.0).abs() < 0.05, "drop {d}");
        assert_eq!(p.take_landing(), None, "landing is consumed once");
    }

    /// Horizontal quad at height `y` spanning x in -50..50, z in z0..z1.
    fn slab(y: f32, z0: f32, z1: f32) -> Vec<[[f32; 3]; 3]> {
        vec![[[-50.0, y, z0], [-50.0, y, z1], [50.0, y, z0]], [[50.0, y, z1], [50.0, y, z0], [-50.0, y, z1]]]
    }

    /// Sloped quad spanning x in -50..50, rising from `y0` at `z0` to `y1` at `z1`.
    fn ramp(y0: f32, y1: f32, z0: f32, z1: f32) -> Vec<[[f32; 3]; 3]> {
        vec![[[-50.0, y0, z0], [-50.0, y1, z1], [50.0, y0, z0]], [[50.0, y1, z1], [50.0, y0, z0], [-50.0, y1, z1]]]
    }

    /// Walks the player towards +z for `secs` at the hero's running speed (c0000 run clip,
    /// 3.67 m/s: slower than the slide-back off steep ground).
    fn walk(p: &mut Player, secs: f32, c: &Collider) {
        for _ in 0..(secs * 60.0) as usize {
            p.move_by([0.0, 3.67 / 60.0], false, 1.0 / 60.0, c);
        }
    }

    /// No "invisible wall" on the Undead Burg route: a short ~50 degree strip (a stair edge
    /// in the Havok collision) pushed the hero back down. Short steep strips with walkable
    /// ground just beyond are climbed like steps; long steep slopes still are not.
    #[test]
    fn short_steep_strips_are_steps_but_steep_slopes_are_not() {
        let mut t = slab(0.0, -50.0, 1.0);
        t.extend(ramp(0.0, 0.32, 1.0, 1.26));
        t.extend(slab(0.32, 1.26, 50.0));
        let c = Collider::new(t, 8.0);
        let mut p = Player::new([0.0, 0.0, 0.0]);
        walk(&mut p, 1.5, &c);
        assert!(p.pos[2] > 2.0 && (p.pos[1] - 0.32).abs() < 0.05, "over the step: {p:?}");

        let mut t = slab(0.0, -50.0, 1.0);
        t.extend(ramp(0.0, 3.0, 1.0, 3.5));
        t.extend(slab(3.0, 3.5, 50.0));
        let c = Collider::new(t, 8.0);
        let mut p = Player::new([0.0, 0.0, 0.0]);
        walk(&mut p, 3.0, &c);
        assert!(p.pos[1] < 0.8 && p.pos[2] < 1.8, "a steep slope can't be walked up: {p:?}");
    }

    #[test]
    fn climbs_stairs_without_fall_damage() {
        let mut t = slab(0.0, -50.0, 1.0);
        for k in 0..10 {
            let (y, z) = (0.3 * (k + 1) as f32, 1.0 + 0.4 * k as f32);
            t.extend(slab(y, z, z + 0.4));
            t.push([[-50.0, y - 0.3, z], [-50.0, y, z], [50.0, y - 0.3, z]]);
            t.push([[50.0, y, z], [50.0, y - 0.3, z], [-50.0, y, z]]);
        }
        t.extend(slab(3.0, 5.0, 50.0));
        let c = Collider::new(t, 4.0);
        let mut p = Player::new([0.0, 0.0, 0.0]);
        run(&mut p, Input::default(), 0.2, &c);
        p.take_landing();
        run(&mut p, Input { mv: [0.0, 1.0], ..Default::default() }, 3.0, &c);
        assert!(p.grounded && (p.pos[1] - 3.0).abs() < 0.01 && p.pos[2] > 6.0, "{p:?}");
        assert!(p.take_landing().map_or(0.0, |d| fall_damage(d, 100.0)) == 0.0);
    }

    #[test]
    fn steep_slope_slides_and_blocks_jump() {
        // 60-degree slope rising towards +z, flat floor at its foot (z < 0).
        let mut t = slab(0.0, -50.0, 0.0);
        let h = 20.0 * 3f32.sqrt();
        t.push([[-50.0, 0.0, 0.0], [-50.0, h, 20.0], [50.0, 0.0, 0.0]]);
        t.push([[50.0, h, 20.0], [50.0, 0.0, 0.0], [-50.0, h, 20.0]]);
        let c = Collider::new(t, 4.0);
        let mut p = Player::new([0.0, 3f32.sqrt() * 5.0 + 0.2, 5.0]);
        p.step(Input::default(), 1.0 / 60.0, &c);
        assert!(!p.grounded, "cannot stand on 60 degrees: {p:?}");
        p.step(Input { jump: true, ..Default::default() }, 1.0 / 60.0, &c);
        assert!(p.vy <= 0.0, "no jumping off a steep slope");
        run(&mut p, Input::default(), 3.0, &c);
        assert!(p.grounded && p.pos[2] < 0.0 && p.pos[1].abs() < 0.01, "slid to the foot: {p:?}");
        assert!(p.take_landing().map_or(0.0, |d| fall_damage(d, 100.0)) == 0.0, "sliding is safe");
    }

    #[test]
    fn gentle_slope_is_walkable() {
        let mut t = slab(0.0, -50.0, 0.0);
        t.push([[-50.0, 0.0, 0.0], [-50.0, 10.0, 20.0], [50.0, 0.0, 0.0]]);
        t.push([[50.0, 10.0, 20.0], [50.0, 0.0, 0.0], [-50.0, 10.0, 20.0]]);
        let c = Collider::new(t, 4.0);
        let mut p = Player::new([0.0, 0.0, -1.0]);
        run(&mut p, Input::default(), 0.2, &c);
        run(&mut p, Input { mv: [0.0, 1.0], ..Default::default() }, 2.0, &c);
        assert!(p.grounded && p.pos[2] > 4.0 && (p.pos[1] - p.pos[2] * 0.5).abs() < 0.05, "{p:?}");
    }

    #[test]
    fn fall_damage_curve() {
        assert_eq!(fall_damage(3.0, 400.0), 0.0);
        assert_eq!(fall_damage(FALL_SAFE, 400.0), 0.0);
        assert!((fall_damage(11.0, 400.0) - 200.0).abs() < 1e-3);
        assert_eq!(fall_damage(30.0, 400.0), 400.0);
    }

    #[test]
    fn long_fall_reports_full_height() {
        let c = floor();
        let mut p = Player::new([0.0, 20.0, 0.0]);
        run(&mut p, Input::default(), 3.0, &c);
        let d = p.take_landing().unwrap();
        assert!((d - 20.0).abs() < 0.05 && fall_damage(d, 100.0) == 100.0, "{d}");
    }

    #[test]
    fn ladder_grab_climb_and_exit_at_top() {
        let ladders = [Ladder { base: [0.0, 0.0, 2.0], top: [0.0, 5.0, 3.0], yaw: 0.0 }];
        let mut p = Player::new([0.0, 0.0, 1.5]);
        assert_eq!(p.try_grab(&[Ladder { base: [9.0, 0.0, 9.0], top: [9.0, 5.0, 9.0], yaw: 0.0 }]), None, "out of reach");
        assert_eq!(p.try_grab(&[Ladder { base: [0.0, 3.0, 2.0], top: [0.0, 9.0, 2.0], yaw: 0.0 }]), None, "mount point above reach");
        assert_eq!(p.try_grab(&ladders), Some(0));
        assert_eq!((p.pos[0], p.pos[2]), (0.0, 2.0));
        let mut steps = 0;
        while p.climb(1.0, 0.05, &ladders) {
            steps += 1;
            assert!(steps < 100);
        }
        assert!((steps as f32 * 0.05 * CLIMB - 5.0).abs() < 0.2, "{steps}");
        assert!(p.climbing.is_none() && p.grounded && p.pos == [0.0, 5.0, 3.0], "{p:?}");
        // Grab from the top and climb back down.
        p.pos = [0.2, 5.0, 3.1];
        assert_eq!(p.try_grab(&ladders), Some(0));
        while p.climb(-1.0, 0.05, &ladders) {}
        assert_eq!(p.pos[1], 0.0);
        assert_eq!(p.take_landing(), None, "ladders never cause fall damage");
    }

    #[test]
    fn walks_forward_at_expected_speed() {
        let c = floor();
        let mut p = Player::new([0.0, 0.0, 0.0]);
        run(&mut p, Input::default(), 0.2, &c);
        run(&mut p, Input { mv: [0.0, 1.0], ..Default::default() }, 1.0, &c);
        assert!((p.pos[2] - WALK).abs() < 0.1, "yaw 0 walks +Z: {p:?}");
        assert!(p.grounded);
    }

    #[test]
    fn jump_leaves_ground_and_returns() {
        let c = floor();
        let mut p = Player::new([0.0, 0.0, 0.0]);
        run(&mut p, Input::default(), 0.2, &c);
        p.step(Input { jump: true, ..Default::default() }, 1.0 / 60.0, &c);
        assert!(!p.grounded && p.vy > 0.0);
        let mut peak = 0.0f32;
        for _ in 0..120 {
            p.step(Input::default(), 1.0 / 60.0, &c);
            peak = peak.max(p.pos[1]);
        }
        assert!(peak > 0.5 && p.grounded);
    }

    #[test]
    fn wall_stops_player() {
        let mut tris = vec![
            [[-50.0, 0.0, -50.0], [-50.0, 0.0, 50.0], [50.0, 0.0, -50.0]],
            [[50.0, 0.0, 50.0], [50.0, 0.0, -50.0], [-50.0, 0.0, 50.0]],
        ];
        tris.push([[-10.0, 0.0, 3.0], [-10.0, 4.0, 3.0], [10.0, 0.0, 3.0]]);
        tris.push([[10.0, 4.0, 3.0], [10.0, 0.0, 3.0], [-10.0, 4.0, 3.0]]);
        let c = Collider::new(tris, 8.0);
        let mut p = Player::new([0.0, 0.0, 0.0]);
        run(&mut p, Input::default(), 0.2, &c);
        run(&mut p, Input { mv: [0.0, 1.0], run: true, ..Default::default() }, 2.0, &c);
        assert!(p.pos[2] <= 3.0 - RADIUS + 0.05, "{p:?}");
    }

    #[test]
    fn looking_clamps_pitch() {
        let c = floor();
        let mut p = Player::new([0.0, 0.0, 0.0]);
        run(&mut p, Input { look: [0.0, 1.0], ..Default::default() }, 3.0, &c);
        assert!(p.pitch <= 1.4 + 1e-6);
    }
}
