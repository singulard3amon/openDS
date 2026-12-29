//! In-engine cutscenes ("remo"): `/remo/scnAABBCC.remobnd.dcx`, played by EMEVD PlayCutscene*.
//!
//! A scene is a list of cuts (`cutNNNN`), each with:
//! - `hkxwin32/aNNNN.hkx`: a Havok clip on a merged skeleton whose bones carry the names of the
//!   map parts they drive: `c0000_0000` is the player, `c2500_0004` that MSB enemy, `o0500_0000`
//!   an object, and every bone below a cast root is prefixed (`c2500_0004_L Thigh`). Map pieces
//!   and collisions (`m0000B1`, `h0001B1`) are roots at the origin.
//! - `camera_win32.sibcam`: the camera's keys per frame (30 fps): position, rotation, FOV.
//!
//! Each cut is laid out around the map pieces it names (`h0025B0`): a piece's bone in the cut
//! and its MSB placement give the cut's frame in the map (the Asylum's pieces sit at
//! (0, 200, 0) in the MSB and at the origin in its cuts; the Painted World's move per cut).

use crate::anim::Clip;
use crate::hkx::Qs;
use crate::{Error, Result};
use crate::hkx::Skeleton;
use crate::vfs::Vfs;

/// One camera key: position, Euler rotation (radians, as stored) and the field of view.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CamKey {
    pub pos: [f32; 3],
    pub rot: [f32; 3],
    pub fov: f32,
}

impl CamKey {
    /// World-axis forward and up vectors: the rotation is Ry * Rz * Rx of the stored angles
    /// and the camera looks down its local -Y with local +Z up (fitted over four scenes: the
    /// view points at the nearest cast member's head within ~14 degrees on average).
    pub fn basis(&self) -> ([f32; 3], [f32; 3]) {
        let [x, y, z] = self.rot;
        let (sx, cx) = x.sin_cos();
        let (sy, cy) = y.sin_cos();
        let (sz, cz) = z.sin_cos();
        let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
        let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
        let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
        let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| -> [[f32; 3]; 3] { std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum())) };
        let m = mul(mul(ry, rz), rx);
        ([-m[0][1], -m[1][1], -m[2][1]], [m[0][2], m[1][2], m[2][2]])
    }
}

/// A cut's camera path, one key per frame.
#[derive(Debug, Clone, Default)]
pub struct Camera {
    pub name: String,
    /// One key per frame from the first keyed frame, which plays at the cut's start.
    pub keys: Vec<CamKey>,
    pub frame: f32,
}

impl Camera {
    /// Reads `camera_win32.sibcam`. Layout (little endian): a header with the last frame
    /// (0x14), the node table offset (0x18), the vec3 pool offset (0x20) and count (0x28); the
    /// node (one camera) holds its name offset, an offset to its transform records
    /// (`[frame, pos, pos_in, pos_out, rot, rot_in, rot_out, scale]`, indices into the pool)
    /// and its FOV track (`[frame, fov, in, out]`).
    pub fn parse(d: &[u8]) -> Result<Camera> {
        let u = |o: usize| -> Result<u32> { d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| Error::Format(format!("sibcam: read past end at {o:#x}"))) };
        let f = |o: usize| -> Result<f32> { u(o).map(f32::from_bits) };
        let node = u(0x18)? as usize;
        let pool = u(0x20)? as usize;
        let pool_n = u(0x28)? as usize;
        let vec3 = |i: usize| -> Result<[f32; 3]> {
            if i >= pool_n {
                return Err(Error::Format(format!("sibcam: vec3 {i} of {pool_n}")));
            }
            let o = pool + i * 12;
            Ok([f(o)?, f(o + 4)?, f(o + 8)?])
        };
        let name_at = u(node)? as usize;
        let name: String = d.get(name_at..).unwrap_or_default().iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
        let track = u(node + 0x38)? as usize;
        let fov_track = u(node + 0x44)? as usize;
        let (recs, n) = (u(track)? as usize, u(track + 4)? as usize);
        // The FOV block is [default, offset, count] or, with a leading interpolation type,
        // [type, default, offset, count].
        let (default_fov, fov_recs, fov_n) = if u(fov_track)? < 16 { (f(fov_track + 4)?, u(fov_track + 8)? as usize, u(fov_track + 12)? as usize) } else { (f(fov_track)?, u(fov_track + 4)? as usize, u(fov_track + 8)? as usize) };
        if fov_recs + fov_n * 16 > d.len() {
            return Err(Error::Format(format!("sibcam: FOV keys past the end ({fov_recs:#x}, {fov_n})")));
        }
        // Keys carry their own frame numbers: sparse, from a scene-time offset (500..2050) or
        // a pre-roll (-30..85). A held key far before the rest is dropped.
        let mut framed: Vec<(i32, CamKey)> = Vec::with_capacity(n);
        for k in 0..n {
            let o = recs + k * 32;
            framed.push((u(o)? as i32, CamKey { pos: vec3(u(o + 4)? as usize)?, rot: vec3(u(o + 16)? as usize)?, fov: default_fov }));
        }
        let mut fovs: Vec<(i32, f32)> = (0..fov_n).map(|k| Ok((u(fov_recs + k * 16)? as i32, f(fov_recs + k * 16 + 4)?))).collect::<Result<_>>()?;
        fovs.sort_by_key(|x| x.0);
        framed.sort_by_key(|x| x.0);
        if framed.len() >= 3 && framed[1].0 - framed[0].0 > 1 && framed[2].0 - framed[1].0 == 1 {
            framed.remove(0);
        }
        let Some(&(first, _)) = framed.first() else { return Err(Error::Format("sibcam: no keys".into())) };
        let last = framed.last().map_or(first, |x| x.0);
        // One key per frame from the first to the last (holding between sparse keys).
        let mut keys = Vec::with_capacity((last - first + 1) as usize);
        let mut j = 0;
        for fr in first..=last {
            while j + 1 < framed.len() && framed[j + 1].0 <= fr {
                j += 1;
            }
            let mut key = framed[j].1;
            if let Some(&(_, v)) = fovs.iter().rev().find(|x| x.0 <= fr).or(fovs.first()) {
                key.fov = v;
            }
            keys.push(key);
        }
        Ok(Camera { name, keys, frame: 1.0 / 30.0 })
    }

    pub fn duration(&self) -> f32 {
        self.keys.len().saturating_sub(1) as f32 * self.frame
    }

    /// The camera at `t` seconds (linear between frames; rotations unwrapped per axis).
    pub fn at(&self, t: f32) -> CamKey {
        let Some(last) = self.keys.len().checked_sub(1) else { return CamKey::default() };
        let x = (t / self.frame).clamp(0.0, last as f32);
        let (i, w) = (x.floor() as usize, x.fract());
        let (a, b) = (self.keys[i], self.keys[(i + 1).min(last)]);
        let lerp = |p: f32, q: f32| p + (q - p) * w;
        let ang = |p: f32, q: f32| p + crate::actor::wrap_angle(q - p) * w;
        CamKey {
            pos: std::array::from_fn(|k| lerp(a.pos[k], b.pos[k])),
            rot: std::array::from_fn(|k| ang(a.rot[k], b.rot[k])),
            fov: lerp(a.fov, b.fov),
        }
    }
}

/// One cut of a scene.
pub struct Cut {
    pub name: String,
    pub clip: Clip,
    pub skeleton: Skeleton,
    pub camera: Camera,
    /// The scene TAE's events for this cut (animation id = the cut's number): sounds (128),
    /// effects and lights.
    pub events: Vec<crate::tae::Event>,
}

/// A sound a cut plays: the TAE's sound type and id (type 4 is the scene's own `p` bank: the
/// narration, `p180101100`...).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub kind: i32,
    pub id: i32,
    /// When it starts: cut time from [`Cut::cues`], scene time from [`Playback::advance`].
    pub at: f32,
}

impl Cue {
    /// DS1's sound name: the type's letter and nine digits (`p180101100`, `o854901001`).
    pub fn name(&self) -> Option<String> {
        let letter = *b"acfopsmvxbg".get(self.kind as usize)? as char;
        Some(format!("{letter}{:09}", self.id))
    }

    /// The narration's subtitle in the movie subtitle table (`menu.msgbnd` FMG 3): voice
    /// `SSSSSSdNN` of scene `SSSSSS` is line `d * 1000 + NN` (180101's five lines are
    /// 1000..1004, 180125's are 2000..2004).
    pub fn subtitle(&self, scene: i64) -> Option<i32> {
        let (s, rest) = (self.id as i64 / 1000, self.id % 1000);
        (self.kind == 4 && s == scene && (100..300).contains(&rest)).then_some(rest / 100 * 1000 + rest % 100)
    }
}

/// A subtitle line timed over its voice: split at sentences (". " before a capital), each shown
/// for its share of the voice by length, as DS1 shows "Yes, indeed." then "The Darksign brands
/// the Undead." over one ten-second line.
pub fn subtitle_lines(text: &str, at: f32, secs: f32) -> Vec<(String, f32, f32)> {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        if matches!(c, '.' | '?' | '!') && chars.get(i + 1) == Some(&' ') && chars.get(i + 2).is_some_and(|n| n.is_uppercase()) {
            parts.push(cur.trim().to_string());
            cur.clear();
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur.trim().to_string());
    }
    let total: usize = parts.iter().map(|p| p.chars().count()).sum::<usize>().max(1);
    let mut t = at;
    parts
        .into_iter()
        .map(|p| {
            let d = secs * p.chars().count() as f32 / total as f32;
            t += d;
            (p, t - d, t)
        })
        .collect()
}

impl Cut {
    /// The animation sets the cut's length (the camera may hold a little longer): scn180101's
    /// cuts add up to 88.7 s, as long as the intro runs in the game.
    pub fn duration(&self) -> f32 {
        if self.clip.duration > 0.0 { self.clip.duration } else { self.camera.duration() }
    }

    /// The sounds starting in (from, to] (cut time; from < 0 includes those at 0).
    pub fn cues(&self, from: f32, to: f32) -> Vec<Cue> {
        let word = |a: &[u8], i: usize| a.get(i * 4..i * 4 + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
        self.events
            .iter()
            .filter(|e| e.kind == 128 && e.start > from && e.start <= to)
            .filter_map(|e| Some(Cue { kind: word(&e.args, 0)?, id: word(&e.args, 1)?, at: e.start }))
            .collect()
    }

    /// Every bone's world transform (scene frame) at `t`.
    pub fn world(&self, t: f32) -> Vec<crate::flver::Affine> {
        let mut pose = self.skeleton.ref_pose.clone();
        self.clip.sample(t, &mut pose);
        crate::anim::world_pose(&self.skeleton, &pose)
    }

    /// The cast's root names: characters and objects (`c2500_0004`, `o0500_0000`).
    pub fn cast(&self) -> Vec<String> {
        self.skeleton.bones.iter().filter(|b| is_part_name(b)).cloned().collect()
    }

    /// Local pose of a character skeleton driven by cast member `part`: bones matched by name
    /// (`part + "_" + bone`), the skeleton's root (`Master`) takes the cast root's transform.
    /// The pose is in the scene frame: skin it with the scene's origin as the model matrix.
    /// None if `part` is not in this cut.
    pub fn pose_for(&self, t: f32, part: &str, sk: &Skeleton) -> Option<Vec<Qs>> {
        let root = self.skeleton.bone(part)?;
        let mut src = self.skeleton.ref_pose.clone();
        self.clip.sample(t.min(self.clip.duration), &mut src);
        let mut out = sk.ref_pose.clone();
        for (i, name) in sk.bones.iter().enumerate() {
            if let Some(j) = self.skeleton.bone(&format!("{part}_{name}")) {
                out[i] = src[j];
            } else if sk.parents.get(i).copied().unwrap_or(-1) < 0 {
                out[i] = src[root];
            }
        }
        Some(out)
    }
}

/// `c2500_0004`, `o0500_0000`: a character or object part name (no bone suffix).
pub fn is_part_name(b: &str) -> bool {
    let bytes = b.as_bytes();
    b.len() == 10 && matches!(bytes[0], b'c' | b'o') && bytes[5] == b'_' && b[1..5].chars().all(|c| c.is_ascii_digit()) && b[6..].chars().all(|c| c.is_ascii_digit())
}

/// A whole cutscene.
pub struct Scene {
    pub id: i64,
    pub cuts: Vec<Cut>,
}

impl Scene {
    /// Loads `scnID` (cuts in name order). Cuts that fail to parse are skipped and logged.
    pub fn load(vfs: &Vfs, id: i64) -> Result<Scene> {
        let files = crate::character::read_bnd(vfs, &format!("/remo/scn{id:06}.remobnd.dcx"))?;
        let mut names: Vec<String> = files.iter().filter_map(|f| f.name.split('\\').find(|p| p.starts_with("cut")).map(str::to_string)).collect();
        names.sort();
        names.dedup();
        let tae = files.iter().find(|f| f.name.ends_with(".tae")).and_then(|f| match crate::tae::parse(&f.data) {
            Ok(t) => Some(t),
            Err(e) => {
                crate::logln!("remo scn{id:06} tae: {e}");
                None
            }
        });
        let mut cuts = Vec::new();
        for n in names {
            let number: u32 = n.trim_start_matches("cut").parse().unwrap_or(u32::MAX);
            let events = tae.as_ref().and_then(|t| t.animations.iter().find(|a| a.id == number)).map(|a| a.events.clone()).unwrap_or_default();
            let find = |suffix: &str| files.iter().find(|f| f.name.contains(&format!("\\{n}\\")) && f.name.ends_with(suffix));
            let (Some(h), Some(c)) = (find(".hkx"), find(".sibcam")) else { continue };
            let cut = (|| -> Result<Cut> {
                let hk = crate::hkx::parse(&h.data)?;
                let o = hk.objects(&h.data)?;
                let at = *o.find("hkaSkeleton").first().ok_or_else(|| Error::Format("remo: no skeleton".into()))?;
                Ok(Cut { name: n.clone(), clip: Clip::parse_hkx(&h.data)?, skeleton: crate::hkx::read_skeleton(&o, at)?, camera: Camera::parse(&c.data)?, events: events.clone() })
            })();
            match cut {
                Ok(c) => cuts.push(c),
                Err(e) => crate::logln!("remo scn{id:06} {n}: {e}"),
            }
        }
        if cuts.is_empty() {
            return Err(Error::Format(format!("remo scn{id:06}: no cuts")));
        }
        Ok(Scene { id, cuts })
    }

    pub fn duration(&self) -> f32 {
        self.cuts.iter().map(Cut::duration).sum()
    }

    /// The cut playing at `t` and the time inside it (None past the end).
    pub fn at(&self, mut t: f32) -> Option<(&Cut, f32)> {
        for c in &self.cuts {
            if t < c.duration() {
                return Some((c, t));
            }
            t -= c.duration();
        }
        None
    }

    /// Map pieces and collisions the scene is laid out on (`m0000B1`, `h0001B1`): its origin in
    /// the map is theirs.
    pub fn anchors(&self) -> Vec<String> {
        let mut v: Vec<String> = self.cuts.iter().flat_map(|c| c.skeleton.bones.iter().filter(|b| (b.starts_with('m') || b.starts_with('h')) && b.contains('B')).cloned()).collect();
        v.sort();
        v.dedup();
        v
    }
}

/// A scene being played: the clock and where each cut sits in the map.
pub struct Playback {
    pub scene: Scene,
    pub t: f32,
    /// Per cut: scene frame -> map (MSB placement of an anchor piece times the inverse of that
    /// piece's bone in the cut).
    pub frames: Vec<crate::flver::Affine>,
    /// The first cut's frame translation (for logs and tests).
    pub origin: [f32; 3],
}

/// The view for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// Horizontal field of view (radians), as stored.
    pub fov: f32,
}

/// An MSB part: name, position and rotation (Euler degrees, as `msb::Part`).
pub type Placed = (String, [f32; 3], [f32; 3]);

impl Playback {
    /// `parts`: the map's MSB parts, to place each cut by its anchors.
    pub fn new(scene: Scene, parts: &[Placed]) -> Playback {
        let place = |a: &str| {
            let bare = a.split('_').next().unwrap_or(a);
            parts.iter().find(|p| p.0 == a || p.0 == bare)
        };
        let mut frames: Vec<Option<crate::flver::Affine>> = scene
            .cuts
            .iter()
            .map(|c| {
                let i = c.skeleton.bones.iter().position(|b| (b.starts_with('m') || b.starts_with('h')) && b.contains('B') && place(b).is_some())?;
                let (_, pos, rot) = place(&c.skeleton.bones[i])?;
                let r = crate::map::rotation(*rot);
                let msb: crate::flver::Affine = std::array::from_fn(|k| [r[k][0], r[k][1], r[k][2], pos[k]]);
                let bone = c.world(0.0)[i];
                Some(crate::flver::affine_mul(&msb, &crate::anim::affine_inverse(&bone)))
            })
            .collect();
        // Cuts without an anchor of their own take the nearest earlier (else later) one's.
        let any = frames.iter().flatten().next().copied().unwrap_or([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]);
        let mut last = any;
        for f in frames.iter_mut() {
            match f {
                Some(m) => last = *m,
                None => *f = Some(last),
            }
        }
        let frames: Vec<crate::flver::Affine> = frames.into_iter().map(|f| f.unwrap_or(any)).collect();
        let origin = frames.first().map_or([0.0; 3], |m| [m[0][3], m[1][3], m[2][3]]);
        crate::logln!("cutscene scn{:06}: {} cuts, {:.1} s, origin {origin:?} (anchors {:?})", scene.id, scene.cuts.len(), scene.duration(), scene.anchors());
        Playback { scene, t: 0.0, frames, origin }
    }

    pub fn done(&self) -> bool {
        self.t >= self.scene.duration()
    }

    /// The cut playing now and the time inside it.
    pub fn cut(&self) -> Option<(&Cut, f32)> {
        self.scene.at(self.t)
    }

    /// Moves the clock on by `dt`; the sounds it passed (across cuts too).
    pub fn advance(&mut self, dt: f32) -> Vec<Cue> {
        let (from, to) = (if self.t <= 0.0 { -1.0 } else { self.t }, self.t + dt);
        self.t = to;
        let mut out = Vec::new();
        let mut start = 0.0;
        for c in &self.scene.cuts {
            let end = start + c.duration();
            if to >= start && from < end {
                let a = if from < start { -1.0 } else { from - start };
                out.extend(c.cues(a, (to - start).min(c.duration())).into_iter().map(|q| Cue { at: q.at + start, ..q }));
            }
            start = end;
        }
        out
    }

    /// The cut playing now: its index and the time inside it.
    fn cut_index(&self) -> Option<(usize, f32)> {
        let mut t = self.t;
        for (i, c) in self.scene.cuts.iter().enumerate() {
            if t < c.duration() {
                return Some((i, t));
            }
            t -= c.duration();
        }
        None
    }

    pub fn view(&self) -> Option<View> {
        let (i, t) = self.cut_index()?;
        let k = self.scene.cuts[i].camera.at(t);
        let (forward, up) = k.basis();
        let m = &self.frames[i];
        Some(View { eye: crate::flver::affine_point(m, k.pos), forward: crate::flver::affine_dir(m, forward), up: crate::flver::affine_dir(m, up), fov: k.fov })
    }

    /// The model matrix the current cut's cast poses are skinned with (scene frame -> map).
    pub fn model(&self) -> crate::flver::Affine {
        self.cut_index().map_or(self.frames[0], |(i, _)| self.frames[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_name_their_sounds_and_the_narration_its_subtitles() {
        let q = |kind, id| Cue { kind, id, at: 0.0 };
        assert_eq!(q(4, 180101100).name().as_deref(), Some("p180101100"));
        assert_eq!(q(3, 854901001).name().as_deref(), Some("o854901001"));
        assert_eq!(q(4, 41).name().as_deref(), Some("p000000041"));
        assert_eq!(q(11, 1).name(), None);
        // The intro's five voices are lines 1000..1004, the crow's 2000..2004.
        assert_eq!(q(4, 180101100).subtitle(180101), Some(1000));
        assert_eq!(q(4, 180101104).subtitle(180101), Some(1004));
        assert_eq!(q(4, 180125200).subtitle(180125), Some(2000));
        // Effects, other scenes' and other types' sounds have none.
        assert_eq!(q(4, 180101999).subtitle(180101), None);
        assert_eq!(q(4, 351001001).subtitle(180126), None);
        assert_eq!(q(3, 180101100).subtitle(180101), None);
    }

    #[test]
    fn a_two_sentence_line_shows_each_sentence_for_its_share() {
        let l = subtitle_lines("Yes, indeed. The Darksign brands the Undead.", 7.6, 10.0);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].0, "Yes, indeed.");
        assert_eq!(l[1].0, "The Darksign brands the Undead.");
        assert!((l[0].1 - 7.6).abs() < 1e-4 && (l[1].2 - 17.6).abs() < 1e-4);
        // About a quarter of the voice: the video shows it for ~2.5 s.
        assert!((2.0..3.5).contains(&(l[0].2 - l[0].1)), "{l:?}");
        assert_eq!(subtitle_lines("...This is your fate.", 47.7, 6.0).len(), 1);
        assert_eq!(subtitle_lines("Gwyn's mighty bolts... and so on", 0.0, 1.0).len(), 1);
    }

    #[test]
    fn the_camera_basis_is_orthonormal_and_looks_down_local_minus_y() {
        let (f, u) = CamKey::default().basis();
        assert_eq!((f, u), ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]));
        // A level camera (x = -pi/2) looks along the horizon with up = +Y.
        let (f, u) = CamKey { rot: [-std::f32::consts::FRAC_PI_2, 0.7, 0.0], ..Default::default() }.basis();
        assert!(f[1].abs() < 1e-5 && (u[1] - 1.0).abs() < 1e-5, "{f:?} {u:?}");
        let dot: f32 = (0..3).map(|i| f[i] * u[i]).sum();
        assert!(dot.abs() < 1e-5);
    }
}
