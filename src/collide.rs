//! Triangle-soup collision on a uniform XZ grid: ground probing and wall sliding.
use std::collections::HashMap;

pub type Tri = [[f32; 3]; 3];

/// Minimum normal Y of a surface that can be stood on (about 45 degrees); steeper
/// surfaces act as walls when walking and make a landed character slide.
pub const WALKABLE_NY: f32 = 0.7;

pub struct Collider {
    tris: Vec<Tri>,
    cell: f32,
    grid: HashMap<(i32, i32), Vec<u32>>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Moller-Trumbore; returns hit distance along `dir` (t >= 0).
pub fn ray_tri(o: [f32; 3], dir: [f32; 3], t: &Tri) -> Option<f32> {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(dir, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(dir, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let d = dot(e2, q) * inv;
    (d >= 0.0).then_some(d)
}

impl Collider {
    pub fn new(tris: Vec<Tri>, cell: f32) -> Collider {
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (i, t) in tris.iter().enumerate() {
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for v in t {
                for (k, c) in [v[0], v[2]].into_iter().enumerate() {
                    lo[k] = lo[k].min(c);
                    hi[k] = hi[k].max(c);
                }
            }
            for cx in (lo[0] / cell).floor() as i32..=(hi[0] / cell).floor() as i32 {
                for cz in (lo[1] / cell).floor() as i32..=(hi[1] / cell).floor() as i32 {
                    grid.entry((cx, cz)).or_default().push(i as u32);
                }
            }
        }
        Collider { tris, cell, grid }
    }

    fn cells_along(&self, a: [f32; 3], b: [f32; 3]) -> Vec<(i32, i32)> {
        let (x0, x1) = ((a[0].min(b[0]) / self.cell).floor() as i32, (a[0].max(b[0]) / self.cell).floor() as i32);
        let (z0, z1) = ((a[2].min(b[2]) / self.cell).floor() as i32, (a[2].max(b[2]) / self.cell).floor() as i32);
        let mut v = Vec::new();
        for x in x0..=x1 {
            for z in z0..=z1 {
                v.push((x, z));
            }
        }
        v
    }

    /// Nearest hit of a ray segment: (distance, unit normal facing the ray origin).
    pub fn raycast(&self, o: [f32; 3], dir: [f32; 3], max: f32) -> Option<(f32, [f32; 3])> {
        let end = [o[0] + dir[0] * max, o[1] + dir[1] * max, o[2] + dir[2] * max];
        let mut best: Option<(f32, [f32; 3])> = None;
        for c in self.cells_along(o, end) {
            for &i in self.grid.get(&c).into_iter().flatten() {
                let t = &self.tris[i as usize];
                if let Some(d) = ray_tri(o, dir, t) {
                    if d <= max && best.map_or(true, |b| d < b.0) {
                        let mut n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                        let l = dot(n, n).sqrt().max(1e-12);
                        n = [n[0] / l, n[1] / l, n[2] / l];
                        if dot(n, dir) > 0.0 {
                            n = [-n[0], -n[1], -n[2]];
                        }
                        best = Some((d, n));
                    }
                }
            }
        }
        best
    }

    /// Removes triangles (e.g. a broken object's) from collision. They become zero-area, which
    /// every query rejects, so the grid stays valid.
    pub fn remove(&mut self, range: std::ops::Range<usize>) {
        let end = range.end.min(self.tris.len());
        for t in &mut self.tris[range.start.min(end)..end] {
            *t = [[0.0, -1.0e9, 0.0]; 3];
        }
    }

    /// Puts triangles back at the same indices: the originals taken out with `remove`, or moved
    /// copies (animated doors and gates), which are also registered in the grid cells they now
    /// cover (stale cells only cost a failed test).
    pub fn restore(&mut self, start: usize, tris: &[Tri]) {
        let end = (start + tris.len()).min(self.tris.len());
        if start >= end {
            return;
        }
        for (k, t) in tris[..end - start].iter().enumerate() {
            let i = start + k;
            if self.tris[i] == *t {
                continue;
            }
            self.tris[i] = *t;
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for v in t {
                for (j, c) in [v[0], v[2]].into_iter().enumerate() {
                    lo[j] = lo[j].min(c);
                    hi[j] = hi[j].max(c);
                }
            }
            if lo[0] < -1.0e8 || hi[0] > 1.0e8 || !(lo[0].is_finite() && hi[1].is_finite()) {
                continue;
            }
            for cx in (lo[0] / self.cell).floor() as i32..=(hi[0] / self.cell).floor() as i32 {
                for cz in (lo[1] / self.cell).floor() as i32..=(hi[1] / self.cell).floor() as i32 {
                    let cell = self.grid.entry((cx, cz)).or_default();
                    // Cells list indices in ascending order.
                    if let Err(at) = cell.binary_search(&(i as u32)) {
                        cell.insert(at, i as u32);
                    }
                }
            }
        }
    }

    /// Highest walkable surface at or below `from_y` at (x, z).
    pub fn ground(&self, x: f32, z: f32, from_y: f32, max_drop: f32) -> Option<f32> {
        self.ground_hit(x, z, from_y, max_drop).map(|h| h.0)
    }

    /// Every surface hit straight below (x, from_y, z) within `max_drop`: (height, triangle index).
    pub fn surfaces(&self, x: f32, z: f32, from_y: f32, max_drop: f32) -> Vec<(f32, usize)> {
        let mut v = Vec::new();
        for &i in self.grid.get(&((x / self.cell).floor() as i32, (z / self.cell).floor() as i32)).into_iter().flatten() {
            if let Some(d) = ray_tri([x, from_y, z], [0.0, -1.0, 0.0], &self.tris[i as usize]) {
                if d <= max_drop {
                    v.push((from_y - d, i as usize));
                }
            }
        }
        v
    }

    /// Like [`ground`](Self::ground) but also returns the surface's upward-facing unit normal.
    pub fn ground_hit(&self, x: f32, z: f32, from_y: f32, max_drop: f32) -> Option<(f32, [f32; 3])> {
        let mut best: Option<(f32, usize)> = None;
        for &i in self.grid.get(&((x / self.cell).floor() as i32, (z / self.cell).floor() as i32)).into_iter().flatten() {
            if let Some(d) = ray_tri([x, from_y, z], [0.0, -1.0, 0.0], &self.tris[i as usize]) {
                if d <= max_drop {
                    let y = from_y - d;
                    if best.map_or(true, |b| y > b.0) {
                        best = Some((y, i as usize));
                    }
                }
            }
        }
        best.map(|(y, i)| {
            let t = &self.tris[i];
            let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            let l = dot(n, n).sqrt().max(1e-12) * if n[1] < 0.0 { -1.0 } else { 1.0 };
            (y, [n[0] / l, n[1] / l, n[2] / l])
        })
    }

    /// Moves `pos` by horizontal `delta`, sliding along walls hit at knee and chest height.
    /// Rays leave from the body's centre and both flanks (±0.9 radius) so pillars and
    /// corners narrower than the body still block it. When only a flank catches an edge (the
    /// centre's way is clear), the body glides around it: the move turns 45 degrees away from
    /// that side instead of stopping against the edge (narrow doorways, wall pillars).
    pub fn slide(&self, pos: [f32; 3], delta: [f32; 2], radius: f32) -> [f32; 3] {
        let mut d = delta;
        let mut deflected = false;
        for _ in 0..3 {
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if len < 1e-6 {
                break;
            }
            let dir = [d[0] / len, 0.0, d[1] / len];
            let side = [-dir[2] * radius * 0.9, dir[0] * radius * 0.9];
            // (distance the centre may travel, wall normal, flank: 0 centre, ±1 side)
            let mut hit: Option<(f32, [f32; 3], f32)> = None;
            let mut centre_blocked = false;
            // Above the character's step-up height so stair risers are climbed, not walls.
            for h in [0.7, 1.3] {
                for k in [0.0f32, 1.0, -1.0] {
                    let o = [pos[0] + side[0] * k, pos[1] + h, pos[2] + side[1] * k];
                    let Some(r) = self.raycast(o, dir, len + radius) else { continue };
                    // Ignore floor-like surfaces; those are handled by ground probing.
                    if r.1[1].abs() >= WALKABLE_NY {
                        continue;
                    }
                    let n = r.1;
                    let p = [o[0] + dir[0] * r.0, o[2] + dir[2] * r.0];
                    // Centre's distance to the wall plane and approach speed towards it.
                    let h0 = n[0] * (pos[0] - p[0]) + n[2] * (pos[2] - p[1]);
                    let cosang = -(dir[0] * n[0] + dir[2] * n[2]);
                    if h0 < 0.0 || cosang <= 0.0 {
                        continue;
                    }
                    let allowed = ((h0 - radius) / cosang.max(0.05)).clamp(0.0, len);
                    if k == 0.0 && allowed < len {
                        centre_blocked = true;
                    }
                    if hit.is_none_or(|b| allowed < b.0) {
                        hit = Some((allowed, n, k));
                    }
                }
            }
            match hit {
                None => break,
                Some((_, _, k)) if k != 0.0 && !centre_blocked && !deflected => {
                    // Edge on one flank only: turn 45 degrees away from it.
                    deflected = true;
                    let (s, c) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
                    // `side` points to the +k flank; rotate `d` towards -k.
                    let away = [-side[0] * k, -side[1] * k];
                    let al = (away[0] * away[0] + away[1] * away[1]).sqrt().max(1e-6);
                    d = [(dir[0] * c + away[0] / al * s) * len, (dir[2] * c + away[1] / al * s) * len];
                }
                Some((allowed, n, _)) => {
                    let rem = len - allowed;
                    let slide = [dir[0] * rem, dir[2] * rem];
                    let dn = slide[0] * n[0] + slide[1] * n[2];
                    d = [dir[0] * allowed + slide[0] - dn * n[0], dir[2] * allowed + slide[1] - dn * n[2]];
                    // Re-test the slid vector once; second pass stops if still blocked.
                }
            }
        }
        [pos[0] + d[0], pos[1], pos[2] + d[1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(y: f32) -> Vec<Tri> {
        vec![
            [[-10.0, y, -10.0], [-10.0, y, 10.0], [10.0, y, -10.0]],
            [[10.0, y, 10.0], [10.0, y, -10.0], [-10.0, y, 10.0]],
        ]
    }

    /// Vertical quad from (x0, z0) to (x1, z1), 3 m tall.
    fn vquad(x0: f32, z0: f32, x1: f32, z1: f32) -> Vec<Tri> {
        vec![[[x0, 0.0, z0], [x0, 3.0, z0], [x1, 0.0, z1]], [[x1, 3.0, z1], [x1, 0.0, z1], [x0, 3.0, z0]]]
    }

    /// No "invisible wall" in the Firelink aqueduct arch: hugging a wall, the shoulder
    /// caught a pillar edge and wedged the hero. An edge on one flank only (centre clear) is
    /// glided around; a wall straight ahead still stops the body.
    #[test]
    fn flank_edges_are_glided_around_but_walls_ahead_stop() {
        // Corridor wall at x = -1 with a pillar sticking out to x = -0.7 at z = 2..2.5.
        let mut t = vquad(-1.0, -10.0, -1.0, 10.0);
        t.extend(vquad(-1.0, 2.0, -0.7, 2.0));
        t.extend(vquad(-0.7, 2.0, -0.7, 2.5));
        t.extend(vquad(-0.7, 2.5, -1.0, 2.5));
        let c = Collider::new(t, 4.0);
        let mut p = [-0.6, 0.0, 0.0];
        for _ in 0..60 {
            p = c.slide(p, [0.0, 0.1], 0.4);
        }
        assert!(p[2] > 3.0, "past the pillar: {p:?}");
        assert!(p[0] > -0.7 + 0.3, "stepped around it, not through it: {p:?}");

        let c = Collider::new(vquad(-5.0, 2.0, 5.0, 2.0), 4.0);
        let mut p = [-0.6, 0.0, 0.0];
        for _ in 0..60 {
            p = c.slide(p, [0.0, 0.1], 0.4);
        }
        assert!(p[2] < 1.65, "a wall ahead stops: {p:?}");
    }

    #[test]
    fn removed_triangles_stop_colliding() {
        let mut tris = quad(0.0);
        tris.extend(quad(2.0));
        let mut c = Collider::new(tris, 4.0);
        assert_eq!(c.ground(1.0, 1.0, 5.0, 100.0), Some(2.0));
        c.remove(2..4);
        assert_eq!(c.ground(1.0, 1.0, 5.0, 100.0), Some(0.0));
        assert!(c.raycast([1.0, 5.0, 1.0], [0.0, -1.0, 0.0], 4.0).is_none());
    }

    #[test]
    fn moved_triangles_collide_where_they_are_now() {
        // A wall at x = 0..1 slides to x = 20..21 (a gate / door leaf moving across cells).
        let wall = |x: f32| -> Vec<Tri> { vec![[[x, 0.0, -1.0], [x, 3.0, -1.0], [x, 0.0, 1.0]], [[x, 3.0, 1.0], [x, 0.0, 1.0], [x, 3.0, -1.0]]] };
        let mut tris = quad(0.0);
        tris.extend(wall(0.5));
        let mut c = Collider::new(tris, 4.0);
        assert!(c.raycast([-2.0, 1.0, 0.0], [1.0, 0.0, 0.0], 5.0).is_some());
        c.restore(2, &wall(20.5));
        assert!(c.raycast([-2.0, 1.0, 0.0], [1.0, 0.0, 0.0], 5.0).is_none(), "old place is free");
        assert!(c.raycast([18.0, 1.0, 0.0], [1.0, 0.0, 0.0], 5.0).is_some(), "new place blocks");
        c.restore(2, &wall(0.5));
        assert!(c.raycast([-2.0, 1.0, 0.0], [1.0, 0.0, 0.0], 5.0).is_some());
    }

    #[test]
    fn ground_finds_floor_below() {
        let c = Collider::new(quad(2.0), 4.0);
        assert_eq!(c.ground(1.0, 1.0, 5.0, 100.0), Some(2.0));
        assert_eq!(c.ground(1.0, 1.0, 1.0, 100.0), None, "floor above the probe is ignored");
        assert_eq!(c.ground(50.0, 50.0, 5.0, 100.0), None);
    }

    #[test]
    fn highest_surface_wins() {
        let mut t = quad(0.0);
        t.extend(quad(3.0));
        let c = Collider::new(t, 4.0);
        assert_eq!(c.ground(0.0, 0.0, 10.0, 100.0), Some(3.0));
    }

    fn wall() -> Vec<Tri> {
        // vertical wall at x = 5 spanning z in [-10, 10], y in [0, 4]
        vec![
            [[5.0, 0.0, -10.0], [5.0, 4.0, -10.0], [5.0, 0.0, 10.0]],
            [[5.0, 4.0, 10.0], [5.0, 0.0, 10.0], [5.0, 4.0, -10.0]],
        ]
    }

    #[test]
    fn wall_blocks_and_slides() {
        let c = Collider::new(wall(), 4.0);
        let p = c.slide([0.0, 0.0, 0.0], [8.0, 0.0], 0.4);
        assert!(p[0] <= 5.0 - 0.4 + 1e-3, "stopped at wall: {p:?}");
        let s = c.slide([4.0, 0.0, 0.0], [1.0, 1.0], 0.4);
        assert!(s[2] > 0.5, "slid along the wall: {s:?}");
        assert!(s[0] <= 5.0 - 0.4 + 1e-3);
    }

    #[test]
    fn narrow_post_beside_the_centre_line_is_glided_around_not_walked_through() {
        // 0.2 m wide post at z = 2, offset 0.2-0.4 m to the side of the walking line: the body's
        // right flank catches it, so the body veers left around it and never overlaps it.
        let post = vec![[[0.2, 0.0, 2.0], [0.4, 0.0, 2.0], [0.2, 3.0, 2.0]], [[0.4, 3.0, 2.0], [0.2, 3.0, 2.0], [0.4, 0.0, 2.0]]];
        let c = Collider::new(post, 4.0);
        let mut p = [0.0, 0.0, 0.0];
        for _ in 0..30 {
            p = c.slide(p, [0.0, 0.1], 0.4);
            // Distance from the body's centre to the post (x 0.2..0.4 at z = 2); the flank rays
            // sit at 0.9 radius, so allow that much.
            let d = (p[0] - p[0].clamp(0.2, 0.4)).hypot(p[2] - 2.0);
            assert!(d >= 0.36 - 1e-3, "overlaps the post: {p:?} ({d})");
        }
        assert!(p[0] < -0.05 && p[2] > 2.5, "went around it: {p:?}");
        // Passing well clear of it is free.
        let q = c.slide([-0.6, 0.0, 0.0], [0.0, 3.0], 0.4);
        assert!((q[2] - 3.0).abs() < 1e-5, "{q:?}");
    }

    #[test]
    fn open_space_moves_freely() {
        let c = Collider::new(wall(), 4.0);
        let p = c.slide([0.0, 0.0, 0.0], [-3.0, 2.0], 0.4);
        assert!((p[0] + 3.0).abs() < 1e-5 && (p[2] - 2.0).abs() < 1e-5);
    }
}
