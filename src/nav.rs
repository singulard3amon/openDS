//! Navigation: a map's NVM navmeshes merged into one triangle graph (A* over triangles plus
//! funnel string-pulling) for NPC pathfinding.
//!
//! DS1 stores one `.nvm` per MSB navmesh part (kind 8) in `/map/{map}/{map}.nvmbnd.dcx`.
//! The meshes are authored nearly in world space; the part transform is applied anyway.
//! Separate meshes don't reference each other, so adjacency is rebuilt from welded vertices,
//! which also stitches neighbouring meshes together. Triangle flags (undecoded) are ignored.
use crate::{bnd3, dcx, msb, nvm, vfs::Vfs, Result};
use std::collections::{BinaryHeap, HashMap};

const WELD: f32 = 0.05;
const CELL: f32 = 4.0;
/// Max vertical distance between a query point and the navmesh surface.
const SNAP_Y: f32 = 2.5;
const MAX_EXPANDED: usize = 30_000;

#[derive(Debug, Clone, Default)]
pub struct NavMesh {
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
    /// Neighbouring triangle across edge k (verts k -> k+1), or -1.
    pub adj: Vec<[i32; 3]>,
    grid: HashMap<(i32, i32), Vec<u32>>,
}

fn cell(x: f32, z: f32) -> (i32, i32) {
    ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Twice the signed XZ area of (a, b, c).
fn area2(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    (c[0] - a[0]) * (b[2] - a[2]) - (b[0] - a[0]) * (c[2] - a[2])
}

impl NavMesh {
    /// Builds the graph from triangle soups (one per navmesh part, already in world space).
    pub fn build(meshes: &[(Vec<[f32; 3]>, Vec<[u32; 3]>)]) -> NavMesh {
        let mut nm = NavMesh::default();
        let mut weld: HashMap<(i32, i32, i32), u32> = HashMap::new();
        for (verts, tris) in meshes {
            let ids: Vec<u32> = verts
                .iter()
                .map(|v| {
                    let k = v.map(|c| (c / WELD).round() as i32);
                    *weld.entry((k[0], k[1], k[2])).or_insert_with(|| {
                        nm.verts.push(*v);
                        nm.verts.len() as u32 - 1
                    })
                })
                .collect();
            for t in tris {
                let t = t.map(|i| ids[i as usize]);
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    nm.tris.push(t);
                }
            }
        }
        let mut edges: HashMap<(u32, u32), Vec<(u32, u8)>> = HashMap::new();
        for (i, t) in nm.tris.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                edges.entry((a.min(b), a.max(b))).or_default().push((i as u32, k as u8));
            }
        }
        nm.adj = vec![[-1; 3]; nm.tris.len()];
        for list in edges.values() {
            for &(t, k) in list {
                if let Some(&(o, _)) = list.iter().find(|(o, _)| *o != t) {
                    nm.adj[t as usize][k as usize] = o as i32;
                }
            }
        }
        for (i, t) in nm.tris.iter().enumerate() {
            let p = t.map(|v| nm.verts[v as usize]);
            let lo = cell(p.iter().map(|v| v[0]).fold(f32::MAX, f32::min), p.iter().map(|v| v[2]).fold(f32::MAX, f32::min));
            let hi = cell(p.iter().map(|v| v[0]).fold(f32::MIN, f32::max), p.iter().map(|v| v[2]).fold(f32::MIN, f32::max));
            for cx in lo.0..=hi.0 {
                for cz in lo.1..=hi.1 {
                    nm.grid.entry((cx, cz)).or_default().push(i as u32);
                }
            }
        }
        nm
    }

    /// Loads and places every navmesh of `map` (e.g. "m10_01_00_00").
    pub fn load(vfs: &Vfs, map: &str) -> Result<NavMesh> {
        let rd = |p: String| vfs.read(&p).and_then(dcx::maybe_decompress);
        let layout = msb::parse(&rd(format!("/map/MapStudio/{map}.msb"))?)?;
        let bnd = rd(format!("/map/{map}/{map}.nvmbnd.dcx")).or_else(|_| rd(format!("/map/{map}/{map}.nvmbnd")))?;
        let mut parts: HashMap<String, Vec<&msb::Part>> = HashMap::new();
        for p in layout.parts.iter().filter(|p| p.kind == 8) {
            if let Some(m) = layout.model_name(p) {
                parts.entry(m.to_lowercase()).or_default().push(p);
            }
        }
        let mut meshes = Vec::new();
        let mut unplaced = 0;
        for f in bnd3::parse(&bnd)? {
            let base = f.name.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
            let stem = base.split('.').next().unwrap_or("");
            // "n1000B1A10" -> model "n1000b1"
            let key = stem.get(..stem.len().saturating_sub(3)).unwrap_or("");
            let Some(ps) = parts.get(key) else {
                unplaced += 1;
                continue;
            };
            let n = nvm::parse(&dcx::maybe_decompress(f.data)?)?;
            let tris: Vec<[u32; 3]> = n.triangles.iter().map(|t| t.verts).collect();
            for p in ps {
                let r = crate::map::rotation(p.rot);
                let verts = n
                    .vertices
                    .iter()
                    .map(|&v| {
                        let a = crate::map::apply(&r, v);
                        [a[0] + p.pos[0], a[1] + p.pos[1], a[2] + p.pos[2]]
                    })
                    .collect();
                meshes.push((verts, tris.clone()));
            }
        }
        let nm = NavMesh::build(&meshes);
        let open = nm.adj.iter().flatten().filter(|&&a| a < 0).count();
        crate::logln!("{map}: navmesh {} parts, {} tris, {} verts, {open} border edges ({unplaced} meshes unplaced)", meshes.len(), nm.tris.len(), nm.verts.len());
        Ok(nm)
    }

    fn corners(&self, t: usize) -> [[f32; 3]; 3] {
        self.tris[t].map(|v| self.verts[v as usize])
    }

    pub fn centroid(&self, t: usize) -> [f32; 3] {
        let [a, b, c] = self.corners(t);
        [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0)
    }

    /// Height of triangle `t`'s plane at (x, z).
    fn height(&self, t: usize, x: f32, z: f32) -> f32 {
        let [a, b, c] = self.corners(t);
        let d = area2(a, b, c);
        if d.abs() < 1e-8 {
            return (a[1] + b[1] + c[1]) / 3.0;
        }
        let p = [x, 0.0, z];
        let (wa, wb) = (area2(p, b, c) / d, area2(a, p, c) / d);
        wa * a[1] + wb * b[1] + (1.0 - wa - wb) * c[1]
    }

    /// Triangle under (or nearest to, within ~2 m) point `p`, preferring the surface closest
    /// in height.
    pub fn locate(&self, p: [f32; 3]) -> Option<usize> {
        let (cx, cz) = cell(p[0], p[2]);
        let mut inside: Option<(usize, f32)> = None;
        let mut near: Option<(usize, f32)> = None;
        for dx in -1..=1 {
            for dz in -1..=1 {
                for &t in self.grid.get(&(cx + dx, cz + dz)).into_iter().flatten() {
                    let t = t as usize;
                    let [a, b, c] = self.corners(t);
                    let (d1, d2, d3) = (area2(a, b, p), area2(b, c, p), area2(c, a, p));
                    let hit = (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0);
                    if hit && dx == 0 && dz == 0 {
                        let dy = (self.height(t, p[0], p[2]) - p[1]).abs();
                        if dy < SNAP_Y && inside.map_or(true, |(_, b)| dy < b) {
                            inside = Some((t, dy));
                        }
                    } else {
                        let d = dist(self.centroid(t), p);
                        if d < 3.0 && near.map_or(true, |(_, b)| d < b) {
                            near = Some((t, d));
                        }
                    }
                }
            }
        }
        inside.or(near).map(|x| x.0)
    }

    /// True when `p` stands inside a navmesh triangle (within 0.5 m vertically): walkable floor.
    pub fn on_mesh(&self, p: [f32; 3]) -> bool {
        self.locate(p).is_some_and(|t| {
            let [a, b, c] = self.corners(t);
            let (d1, d2, d3) = (area2(a, b, p), area2(b, c, p), area2(c, a, p));
            let inside = (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0);
            inside && (self.height(t, p[0], p[2]) - p[1]).abs() < 0.5
        })
    }

    /// Triangle corridor from `a` to `b` (A* over triangle centroids).
    pub fn corridor(&self, a: usize, b: usize) -> Option<Vec<usize>> {
        if a == b {
            return Some(vec![a]);
        }
        let goal = self.centroid(b);
        let mut g: HashMap<usize, f32> = HashMap::from([(a, 0.0)]);
        let mut from: HashMap<usize, usize> = HashMap::new();
        // Max-heap on negated f-cost bits (non-negative floats order like their bits).
        let mut open = BinaryHeap::from([(std::cmp::Reverse(0u32), a)]);
        let mut expanded = 0;
        while let Some((_, t)) = open.pop() {
            if t == b {
                let mut path = vec![b];
                while let Some(&p) = from.get(path.last().unwrap()) {
                    path.push(p);
                }
                path.reverse();
                return Some(path);
            }
            expanded += 1;
            if expanded > MAX_EXPANDED {
                return None;
            }
            let ct = self.centroid(t);
            let gt = g[&t];
            for &n in &self.adj[t] {
                if n < 0 {
                    continue;
                }
                let n = n as usize;
                let cn = self.centroid(n);
                let ng = gt + dist(ct, cn);
                if g.get(&n).map_or(true, |&old| ng < old) {
                    g.insert(n, ng);
                    from.insert(n, t);
                    let f = ng + dist(cn, goal);
                    open.push((std::cmp::Reverse(f.to_bits()), n));
                }
            }
        }
        None
    }

    /// Shared edge (left, right) between adjacent triangles as seen travelling from `t` to `n`.
    fn portal(&self, t: usize, n: usize) -> Option<([f32; 3], [f32; 3])> {
        let k = self.adj[t].iter().position(|&x| x == n as i32)?;
        let (a, b) = (self.verts[self.tris[t][k] as usize], self.verts[self.tris[t][(k + 1) % 3] as usize]);
        let (ct, cn) = (self.centroid(t), self.centroid(n));
        // Order the endpoints by side of the travel direction (the funnel relies on it).
        Some(if area2(ct, cn, a) < area2(ct, cn, b) { (a, b) } else { (b, a) })
    }

    /// Smoothed path (waypoints from `from` to `to`, inclusive) or None when unreachable.
    pub fn path(&self, from: [f32; 3], to: [f32; 3]) -> Option<Vec<[f32; 3]>> {
        let (a, b) = (self.locate(from)?, self.locate(to)?);
        let tris = self.corridor(a, b)?;
        let mut portals = vec![(from, from)];
        for w in tris.windows(2) {
            portals.push(self.portal(w[0], w[1])?);
        }
        portals.push((to, to));
        Some(funnel(&portals))
    }
}

/// Simple stupid funnel algorithm (Mononen) over (left, right) portals in XZ.
fn funnel(portals: &[([f32; 3], [f32; 3])]) -> Vec<[f32; 3]> {
    let mut pts = vec![portals[0].0];
    let (mut apex, mut left, mut right) = (portals[0].0, portals[0].0, portals[0].1);
    let (mut left_i, mut right_i) = (0usize, 0usize);
    let mut apex_i: usize;
    let mut i = 1;
    let same = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).abs() < 1e-4 && (a[2] - b[2]).abs() < 1e-4;
    while i < portals.len() {
        let (l, r) = portals[i];
        if area2(apex, right, r) <= 0.0 {
            if same(apex, right) || area2(apex, left, r) > 0.0 {
                right = r;
                right_i = i;
            } else {
                pts.push(left);
                apex = left;
                apex_i = left_i;
                (left, right, left_i, right_i) = (apex, apex, apex_i, apex_i);
                i = apex_i + 1;
                continue;
            }
        }
        if area2(apex, left, l) >= 0.0 {
            if same(apex, left) || area2(apex, right, l) < 0.0 {
                left = l;
                left_i = i;
            } else {
                pts.push(right);
                apex = right;
                apex_i = right_i;
                (left, right, left_i, right_i) = (apex, apex, apex_i, apex_i);
                i = apex_i + 1;
                continue;
            }
        }
        i += 1;
    }
    let end = portals[portals.len() - 1].0;
    if pts.last().map_or(true, |&p| !same(p, end)) {
        pts.push(end);
    }
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit squares on the XZ grid; `cells` lists (x, z) of walkable squares.
    fn grid_mesh(cells: &[(i32, i32)]) -> NavMesh {
        let meshes: Vec<_> = cells
            .iter()
            .map(|&(x, z)| {
                let (x, z) = (x as f32, z as f32);
                let v = vec![[x, 0.0, z], [x + 1.0, 0.0, z], [x, 0.0, z + 1.0], [x + 1.0, 0.0, z + 1.0]];
                (v, vec![[0, 2, 1], [3, 1, 2]])
            })
            .collect();
        NavMesh::build(&meshes)
    }

    #[test]
    fn welds_separate_meshes_into_one_graph() {
        let n = grid_mesh(&[(0, 0), (1, 0)]);
        assert_eq!(n.verts.len(), 6);
        assert_eq!(n.tris.len(), 4);
        let a = n.locate([0.2, 0.0, 0.5]).unwrap();
        let b = n.locate([1.8, 0.0, 0.5]).unwrap();
        assert_eq!(n.corridor(a, b).unwrap().len(), 4);
    }

    #[test]
    fn straight_corridor_is_a_straight_line() {
        let n = grid_mesh(&(0..6).map(|x| (x, 0)).collect::<Vec<_>>());
        let p = n.path([0.3, 0.0, 0.4], [5.6, 0.0, 0.7]).unwrap();
        assert_eq!(p.len(), 2, "{p:?}");
    }

    #[test]
    fn path_bends_around_a_corner() {
        // L shape: along x at z=0, then up x=4 column.
        let mut cells: Vec<_> = (0..5).map(|x| (x, 0)).collect();
        cells.extend((1..5).map(|z| (4, z)));
        let n = grid_mesh(&cells);
        let p = n.path([0.3, 0.0, 0.4], [4.6, 0.0, 4.7]).unwrap();
        assert_eq!(p.len(), 3, "{p:?}");
        // The single bend is the inner corner (4, 1).
        assert!((p[1][0] - 4.0).abs() < 1e-3 && (p[1][2] - 1.0).abs() < 1e-3, "{p:?}");
        // Every segment stays on the mesh.
        for w in p.windows(2) {
            for s in 1..20 {
                let t = s as f32 / 20.0;
                let q = [0, 1, 2].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t);
                assert!(n.locate(q).is_some(), "{q:?} off mesh");
            }
        }
    }

    #[test]
    fn disconnected_islands_have_no_path() {
        let n = grid_mesh(&[(0, 0), (5, 5)]);
        assert!(n.path([0.5, 0.0, 0.5], [5.5, 0.0, 5.5]).is_none());
    }

    #[test]
    fn locate_prefers_the_nearest_floor() {
        // Two stacked floors.
        let meshes = vec![
            (vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 0.0, 4.0]], vec![[0, 2, 1]]),
            (vec![[0.0, 5.0, 0.0], [4.0, 5.0, 0.0], [0.0, 5.0, 4.0]], vec![[0, 2, 1]]),
        ];
        let n = NavMesh::build(&meshes);
        assert_eq!(n.locate([1.0, 0.2, 1.0]), Some(0));
        assert_eq!(n.locate([1.0, 5.1, 1.0]), Some(1));
    }
}
