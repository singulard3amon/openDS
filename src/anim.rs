//! Skeletal animation: Havok spline-compressed track decoding, sampling, blending and
//! skinning palettes. Built on `hkx::AnimData` / `hkx::Skeleton`.
use crate::flver::{self, Affine};
use crate::hkx::{AnimData, Qs, Skeleton};
use crate::{fmt_err, Result};

/// Spline control points for up to 4 components; static components are folded in as constants.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spline<const N: usize> {
    pub degree: usize,
    pub knots: Vec<f32>,
    pub ctrl: Vec<[f32; N]>,
}

impl<const N: usize> Spline<N> {
    fn constant(v: [f32; N]) -> Self {
        Spline { degree: 0, knots: Vec::new(), ctrl: vec![v] }
    }

    /// Evaluates at `u` (frame within block) using de Boor basis functions.
    pub fn eval(&self, u: f32) -> [f32; N] {
        let n = self.ctrl.len();
        if n == 1 || self.degree == 0 || self.knots.len() < n + self.degree + 1 {
            return self.ctrl[0];
        }
        let p = self.degree;
        let k = &self.knots;
        let span = if u >= k[n] {
            n - 1
        } else if u <= k[p] {
            p
        } else {
            let (mut lo, mut hi) = (p, n);
            let mut mid = (lo + hi) / 2;
            while u < k[mid] || u >= k[mid + 1] {
                if u < k[mid] {
                    hi = mid;
                } else {
                    lo = mid;
                }
                mid = (lo + hi) / 2;
            }
            mid
        };
        let mut basis = [0.0f32; 8];
        let (mut left, mut right) = ([0.0f32; 8], [0.0f32; 8]);
        basis[0] = 1.0;
        for j in 1..=p.min(7) {
            left[j] = u - k[span + 1 - j];
            right[j] = k[span + j] - u;
            let mut saved = 0.0;
            for r in 0..j {
                let den = right[r + 1] + left[j - r];
                let tmp = if den.abs() > 1e-9 { basis[r] / den } else { 0.0 };
                basis[r] = saved + right[r + 1] * tmp;
                saved = left[j - r] * tmp;
            }
            basis[j] = saved;
        }
        let mut out = [0.0f32; N];
        for (i, b) in basis.iter().enumerate().take(p + 1) {
            let c = &self.ctrl[(span - p + i).min(n - 1)];
            for a in 0..N {
                out[a] += b * c[a];
            }
        }
        out
    }
}

#[derive(Debug, Clone, Default)]
pub struct TrackBlock {
    pub pos: Spline<3>,
    pub rot: Spline<4>,
    pub scale: Spline<3>,
}

/// Bytes per quaternion and alignment for each rotation quantization.
fn rot_size_align(q: u8) -> Option<(usize, usize)> {
    Some(match q {
        0 => (4, 4),  // POLAR32
        1 => (5, 1),  // THREECOMP40
        2 => (6, 2),  // THREECOMP48
        3 => (3, 1),  // THREECOMP24
        4 => (2, 2),  // STRAIGHT16
        5 => (16, 4), // UNCOMPRESSED
        _ => return None,
    })
}

fn insert_w(c: [f32; 3], w: f32, at: usize) -> [f32; 4] {
    let mut o = [0.0; 4];
    let mut k = 0;
    for (i, v) in o.iter_mut().enumerate() {
        if i == at {
            *v = w;
        } else {
            *v = c[k];
            k += 1;
        }
    }
    o
}

fn finish_w(c: [f32; 3], neg: bool) -> f32 {
    let w = (1.0 - c[0] * c[0] - c[1] * c[1] - c[2] * c[2]).max(0.0).sqrt();
    if neg { -w } else { w }
}

/// Decodes one quantized quaternion (x, y, z, w).
pub fn read_quat(b: &[u8], q: u8) -> Option<[f32; 4]> {
    match q {
        1 => {
            let mut v = 0u64;
            for (i, &x) in b.get(..5)?.iter().enumerate() {
                v |= (x as u64) << (8 * i);
            }
            const F: f32 = 0.000_345_436;
            let c = [0, 12, 24].map(|s| (((v >> s) & 0xFFF) as i32 - 2047) as f32 * F);
            Some(insert_w(c, finish_w(c, (v >> 38) & 1 != 0), ((v >> 36) & 3) as usize))
        }
        2 => {
            if b.len() < 6 {
                return None;
            }
            let s: Vec<u16> = (0..3).map(|i| u16::from_le_bytes([b[i * 2], b[i * 2 + 1]])).collect();
            let shift = (((s[1] >> 14) & 2) | ((s[0] >> 15) & 1)) as usize;
            const F: f32 = 0.000_043_161;
            let c = [0, 1, 2].map(|i| ((s[i] & 0x7FFF) as i32 - 16383) as f32 * F);
            Some(insert_w(c, finish_w(c, s[2] >> 15 != 0), shift))
        }
        5 => {
            let f = |i: usize| b.get(i * 4..i * 4 + 4).map(|x| f32::from_le_bytes(x.try_into().unwrap()));
            Some([f(0)?, f(1)?, f(2)?, f(3)?])
        }
        _ => None,
    }
}

struct Cur<'a> {
    d: &'a [u8],
    o: usize,
}

impl<'a> Cur<'a> {
    fn align(&mut self, a: usize) {
        self.o = self.o.div_ceil(a) * a;
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.d.get(self.o..self.o + n).ok_or_else(|| crate::Error::Format("spline data truncated".into()))?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    /// Spline header: (control point count, degree, knots).
    fn header(&mut self, frames: usize) -> Result<(usize, usize, Vec<f32>)> {
        let items = self.u16()? as usize;
        let degree = self.u8()? as usize;
        let knots: Vec<f32> = self.bytes(items + degree + 2)?.iter().map(|&k| k as f32).collect();
        if degree == 0 || degree > 6 || items + 1 < degree + 1 || knots.windows(2).any(|w| w[1] < w[0]) || knots.last().copied().unwrap_or(0.0) > frames as f32 + 1.0 {
            return fmt_err(format!("implausible spline header: items {items} degree {degree}"));
        }
        Ok((items + 1, degree, knots))
    }
}

/// Position/scale channel: per-axis flags (static bit i, spline bit 4+i).
fn read_vec3(c: &mut Cur, flags: u8, quant: u8, default: f32, frames: usize) -> Result<Spline<3>> {
    if flags & 0x70 == 0 {
        let mut v = [default; 3];
        for (i, x) in v.iter_mut().enumerate() {
            if flags & (1 << i) != 0 {
                *x = c.f32()?;
            }
        }
        c.align(4);
        return Ok(Spline::constant(v));
    }
    let (n, degree, knots) = c.header(frames)?;
    c.align(4);
    let mut range = [(default, default); 3];
    let mut spline_axes = [false; 3];
    for i in 0..3 {
        if flags & (0x10 << i) != 0 {
            range[i] = (c.f32()?, c.f32()?);
            spline_axes[i] = true;
        } else if flags & (1 << i) != 0 {
            let v = c.f32()?;
            range[i] = (v, v);
        }
    }
    let mut ctrl = Vec::with_capacity(n);
    for _ in 0..n {
        let mut p = [0.0; 3];
        for i in 0..3 {
            p[i] = if spline_axes[i] {
                let t = if quant == 0 { c.u8()? as f32 / 255.0 } else { c.u16()? as f32 / 65535.0 };
                range[i].0 + (range[i].1 - range[i].0) * t
            } else {
                range[i].0
            };
        }
        ctrl.push(p);
    }
    c.align(4);
    Ok(Spline { degree, knots, ctrl })
}

fn read_rot(c: &mut Cur, flags: u8, quant: u8, frames: usize) -> Result<Spline<4>> {
    let (size, align) = rot_size_align(quant).ok_or_else(|| crate::Error::Format(format!("rotation quantization {quant}")))?;
    let quat = |c: &mut Cur| -> Result<[f32; 4]> {
        let b = c.bytes(size)?;
        read_quat(b, quant).ok_or_else(|| crate::Error::Format(format!("unsupported rotation quantization {quant}")))
    };
    let out = if flags & 0xF0 != 0 {
        let (n, degree, knots) = c.header(frames)?;
        c.align(align);
        let mut ctrl = Vec::with_capacity(n);
        for _ in 0..n {
            ctrl.push(quat(c)?);
        }
        Spline { degree, knots, ctrl }
    } else if flags & 0x0F != 0 {
        c.align(align);
        Spline::constant(quat(c)?)
    } else {
        Spline::constant([0.0, 0.0, 0.0, 1.0])
    };
    c.align(4);
    Ok(out)
}

/// Decodes every block of a spline-compressed animation into per-track splines.
pub fn decode_spline(a: &AnimData) -> Result<Vec<Vec<TrackBlock>>> {
    let mut blocks = Vec::with_capacity(a.blocks);
    let block_frames = a.max_frames_per_block;
    let mask_size = a.tracks * 4 + a.float_tracks;
    for b in 0..a.blocks {
        let start = a.block_offsets[b] as usize;
        let masks = a.data.get(start..start + a.tracks * 4).ok_or_else(|| crate::Error::Format("mask out of range".into()))?;
        let data_off = match a.transform_offsets.get(b) {
            Some(&t) => start + t as usize,
            None => (start + mask_size).div_ceil(4) * 4,
        };
        let mut c = Cur { d: &a.data, o: data_off };
        let mut tracks = Vec::with_capacity(a.tracks);
        for t in 0..a.tracks {
            let m = &masks[t * 4..t * 4 + 4];
            let (pq, rq, sq) = (m[0] & 3, (m[0] >> 2) & 0xF, (m[0] >> 6) & 3);
            let ctx = |e: crate::Error| crate::Error::Format(format!("block {b} track {t}: {e}"));
            let pos = read_vec3(&mut c, m[1], pq, 0.0, block_frames).map_err(ctx)?;
            let rot = read_rot(&mut c, m[2], rq, block_frames).map_err(ctx)?;
            let scale = read_vec3(&mut c, m[3], sq, 1.0, block_frames).map_err(ctx)?;
            tracks.push(TrackBlock { pos, rot, scale });
        }
        blocks.push(tracks);
    }
    Ok(blocks)
}

pub fn normalize_q(q: [f32; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 1e-8 { q.map(|x| x / l) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// Normalized lerp with hemisphere correction.
pub fn nlerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let s = if d < 0.0 { -1.0 } else { 1.0 };
    normalize_q([0, 1, 2, 3].map(|i| a[i] * (1.0 - t) + b[i] * s * t))
}

pub fn blend(a: &Qs, b: &Qs, t: f32) -> Qs {
    let l = |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * t);
    Qs { t: l(a.t, b.t), q: nlerp(a.q, b.q, t), s: l(a.s, b.s) }
}

/// T * R * S as a 3x4 affine.
pub fn qs_affine(x: &Qs) -> Affine {
    let [qx, qy, qz, qw] = x.q;
    let r = [
        [1.0 - 2.0 * (qy * qy + qz * qz), 2.0 * (qx * qy - qz * qw), 2.0 * (qx * qz + qy * qw)],
        [2.0 * (qx * qy + qz * qw), 1.0 - 2.0 * (qx * qx + qz * qz), 2.0 * (qy * qz - qx * qw)],
        [2.0 * (qx * qz - qy * qw), 2.0 * (qy * qz + qx * qw), 1.0 - 2.0 * (qx * qx + qy * qy)],
    ];
    let mut m = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * x.s[j];
        }
        m[i][3] = x.t[i];
    }
    m
}

/// Inverse of an affine transform (general 3x3 inverse).
pub fn affine_inverse(m: &Affine) -> Affine {
    let a = |i: usize, j: usize| m[i][j];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det.abs() < 1e-12 {
        return flver::IDENTITY;
    }
    let id = 1.0 / det;
    let mut r = [[0.0; 4]; 3];
    r[0][0] = (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) * id;
    r[0][1] = (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) * id;
    r[0][2] = (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) * id;
    r[1][0] = (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) * id;
    r[1][1] = (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) * id;
    r[1][2] = (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) * id;
    r[2][0] = (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) * id;
    r[2][1] = (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) * id;
    r[2][2] = (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) * id;
    for i in 0..3 {
        r[i][3] = -(r[i][0] * m[0][3] + r[i][1] * m[1][3] + r[i][2] * m[2][3]);
    }
    r
}

/// Model-space bone transforms from local poses (parents always precede children in Havok).
pub fn world_pose(sk: &Skeleton, local: &[Qs]) -> Vec<Affine> {
    let mut out: Vec<Affine> = Vec::with_capacity(local.len());
    for (i, l) in local.iter().enumerate() {
        let m = qs_affine(l);
        let p = sk.parents.get(i).copied().unwrap_or(-1);
        out.push(if p >= 0 && (p as usize) < i { flver::affine_mul(&out[p as usize], &m) } else { m });
    }
    out
}

/// A decoded, sampleable animation clip.
#[derive(Debug, Clone, Default)]
pub struct Clip {
    pub duration: f32,
    pub frame_duration: f32,
    pub frames: usize,
    pub frames_per_block: usize,
    pub blocks: Vec<Vec<TrackBlock>>,
    /// Interleaved clips: frames * tracks transforms.
    pub raw: Vec<Qs>,
    pub tracks: usize,
    pub track_to_bone: Vec<i16>,
    /// (x, y, z, yaw) root motion samples, one per frame.
    pub root_motion: Vec<[f32; 4]>,
}

impl Clip {
    pub fn from_data(a: &AnimData) -> Result<Clip> {
        let blocks = if a.class == "hkaSplineCompressedAnimation" { decode_spline(a)? } else { Vec::new() };
        Ok(Clip {
            duration: a.duration,
            frame_duration: if a.frame_duration > 0.0 { a.frame_duration } else { 1.0 / 30.0 },
            frames: a.frames,
            frames_per_block: a.max_frames_per_block,
            blocks,
            raw: a.raw.clone(),
            tracks: a.tracks,
            track_to_bone: a.track_to_bone.clone(),
            root_motion: a.root_motion.clone(),
        })
    }

    pub fn parse_hkx(d: &[u8]) -> Result<Clip> {
        let h = crate::hkx::parse(d)?;
        let o = h.objects(d)?;
        Clip::from_data(&crate::hkx::read_animation(&o)?)
    }

    fn track_bone(&self, t: usize) -> usize {
        self.track_to_bone.get(t).map_or(t, |&b| b.max(0) as usize)
    }

    /// Writes the pose at time `t` (seconds, clamped) into `pose` for every animated bone.
    pub fn sample(&self, t: f32, pose: &mut [Qs]) {
        let f = (t.clamp(0.0, self.duration) / self.frame_duration).min(self.frames.saturating_sub(1) as f32);
        if !self.blocks.is_empty() {
            let per = (self.frames_per_block - 1).max(1) as f32;
            let b = ((f / per) as usize).min(self.blocks.len() - 1);
            let u = f - b as f32 * per;
            for (t, tb) in self.blocks[b].iter().enumerate() {
                if let Some(p) = pose.get_mut(self.track_bone(t)) {
                    *p = Qs { t: tb.pos.eval(u), q: normalize_q(tb.rot.eval(u)), s: tb.scale.eval(u) };
                }
            }
        } else if self.tracks > 0 && self.frames > 0 {
            let f0 = (f.floor() as usize).min(self.frames - 1);
            let f1 = (f0 + 1).min(self.frames - 1);
            let w = f - f0 as f32;
            for t in 0..self.tracks {
                let (a, b) = (self.raw[f0 * self.tracks + t], self.raw[f1 * self.tracks + t]);
                if let Some(p) = pose.get_mut(self.track_bone(t)) {
                    *p = blend(&a, &b, w);
                }
            }
        }
    }

    /// Root motion (x, y, z, yaw) accumulated at time `t`, interpolated between samples.
    pub fn root_at(&self, t: f32) -> [f32; 4] {
        let n = self.root_motion.len();
        if n == 0 {
            return [0.0; 4];
        }
        let f = (t.clamp(0.0, self.duration) / self.duration.max(1e-6)) * (n - 1) as f32;
        let i = (f.floor() as usize).min(n - 1);
        let j = (i + 1).min(n - 1);
        let w = f - i as f32;
        [0, 1, 2, 3].map(|k| self.root_motion[i][k] * (1.0 - w) + self.root_motion[j][k] * w)
    }
}

/// Maps FLVER bones to skeleton bones by name and precomputes inverse bind matrices.
#[derive(Debug, Clone)]
pub struct Binding {
    /// FLVER bone -> skeleton bone (None: follows its bind pose relative to the nearest mapped parent).
    pub map: Vec<Option<usize>>,
    pub inv_bind: Vec<Affine>,
    pub bind_world: Vec<Affine>,
    pub parents: Vec<i32>,
}

impl Binding {
    pub fn new(model: &flver::Model, sk: &Skeleton) -> Binding {
        let bind_world = model.bone_world();
        Binding {
            map: model.bones.iter().map(|b| sk.bone(&b.name)).collect(),
            inv_bind: bind_world.iter().map(affine_inverse).collect(),
            bind_world,
            parents: model.bones.iter().map(|b| b.parent).collect(),
        }
    }

    pub fn mapped(&self) -> usize {
        self.map.iter().filter(|m| m.is_some()).count()
    }

    /// Current model-space transform of every FLVER bone given the skeleton world pose.
    pub fn bone_world(&self, world: &[Affine]) -> Vec<Affine> {
        let mut out: Vec<Affine> = Vec::with_capacity(self.map.len());
        for i in 0..self.map.len() {
            let m = match self.map[i].and_then(|s| world.get(s)) {
                Some(w) => *w,
                None => {
                    let p = self.parents[i];
                    if p >= 0 && (p as usize) < i {
                        // Keep the bind offset from the (already animated) parent.
                        let rel = flver::affine_mul(&self.inv_bind[p as usize], &self.bind_world[i]);
                        flver::affine_mul(&out[p as usize], &rel)
                    } else {
                        self.bind_world[i]
                    }
                }
            };
            out.push(m);
        }
        out
    }

    /// Skinning matrices (current * inverse bind) per FLVER bone.
    pub fn skin(&self, world: &[Affine]) -> Vec<Affine> {
        self.bone_world(world).iter().zip(&self.inv_bind).map(|(w, ib)| flver::affine_mul(w, ib)).collect()
    }
}

/// Smooth cross-fading animation player for one character.
#[derive(Debug, Clone)]
pub struct Player {
    pub clip: usize,
    pub time: f32,
    pub looping: bool,
    /// Playback speed multiplier (locomotion matched to the actual move speed).
    pub rate: f32,
    /// Clip faded out from: (clip, time, looping).
    prev: Option<(usize, f32, bool)>,
    fade: f32,
    fade_len: f32,
}

impl Default for Player {
    fn default() -> Player {
        Player { clip: 0, time: 0.0, looping: false, rate: 1.0, prev: None, fade: 0.0, fade_len: 0.0 }
    }
}

impl Player {
    /// Switches to `clip`, cross-fading over `fade` seconds. Asking for the loop that is
    /// already playing keeps it running (callers may request their loop every frame).
    pub fn play(&mut self, clip: usize, looping: bool, fade: f32) {
        if clip == self.clip && looping && self.looping {
            return;
        }
        self.prev = (fade > 0.0).then_some((self.clip, self.time, self.looping));
        self.clip = clip;
        self.time = 0.0;
        self.looping = looping;
        self.fade = 0.0;
        self.fade_len = fade;
    }

    pub fn advance(&mut self, dt: f32, clips: &[Clip]) {
        let Some(c) = clips.get(self.clip) else { return };
        let step = dt * self.rate.max(0.0);
        self.time += step;
        if self.looping && c.duration > 0.0 {
            self.time %= c.duration;
        }
        if let Some((pc, pt, pl)) = self.prev.as_mut() {
            *pt += step;
            if let Some(p) = clips.get(*pc) {
                if *pl && p.duration > 0.0 {
                    *pt %= p.duration;
                } else {
                    *pt = pt.min(p.duration);
                }
            }
            self.fade += dt;
            if self.fade >= self.fade_len {
                self.prev = None;
            }
        }
    }

    pub fn finished(&self, clips: &[Clip]) -> bool {
        !self.looping && clips.get(self.clip).is_none_or(|c| self.time >= c.duration)
    }

    /// Local pose (reference pose overridden by the clip, cross-faded from the previous clip).
    pub fn pose(&self, sk: &Skeleton, clips: &[Clip]) -> Vec<Qs> {
        let mut cur = sk.ref_pose.clone();
        if let Some(c) = clips.get(self.clip) {
            c.sample(self.time, &mut cur);
        }
        if let Some((pc, pt, _)) = self.prev {
            let mut old = sk.ref_pose.clone();
            if let Some(c) = clips.get(pc) {
                c.sample(pt, &mut old);
            }
            let w = (self.fade / self.fade_len.max(1e-4)).clamp(0.0, 1.0);
            for (a, b) in cur.iter_mut().zip(&old) {
                *a = blend(b, a, w);
            }
        }
        cur
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spline_linear_and_clamped() {
        let s = Spline::<1> { degree: 1, knots: vec![0.0, 0.0, 10.0, 10.0], ctrl: vec![[0.0], [10.0]] };
        assert!((s.eval(5.0)[0] - 5.0).abs() < 1e-5);
        assert_eq!(s.eval(10.0)[0], 10.0);
        let q = Spline::<1> { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 4.0, 4.0, 4.0, 4.0], ctrl: vec![[0.0], [1.0], [2.0], [3.0]] };
        assert!((q.eval(2.0)[0] - 1.5).abs() < 1e-5, "{:?}", q.eval(2.0));
        assert_eq!(q.eval(0.0)[0], 0.0);
    }

    #[test]
    fn quaternion_decoders() {
        // THREECOMP40: all three stored components at centre (0), w positive, shift 3 -> identity.
        let v: u64 = 2047 | (2047 << 12) | (2047 << 24) | (3 << 36);
        let b = v.to_le_bytes();
        let q = read_quat(&b[..5], 1).unwrap();
        assert!((q[3] - 1.0).abs() < 1e-6 && q[0].abs() < 1e-6, "{q:?}");
        // Same with w placed first (shift 0) and negative.
        let v: u64 = 2047 | (2047 << 12) | (2047 << 24) | (1 << 38);
        let q = read_quat(&v.to_le_bytes()[..5], 1).unwrap();
        assert!((q[0] + 1.0).abs() < 1e-6, "{q:?}");
        // THREECOMP48: centre values, shift 3 encoded as x bit15 + y bit15.
        let s = [16383u16 | 0x8000, 16383 | 0x8000, 16383];
        let b: Vec<u8> = s.iter().flat_map(|x| x.to_le_bytes()).collect();
        let q = read_quat(&b, 2).unwrap();
        assert!((q[3] - 1.0).abs() < 1e-6, "{q:?}");
    }

    fn put_u16(d: &mut Vec<u8>, v: u16) {
        d.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f32(d: &mut Vec<u8>, v: f32) {
        d.extend_from_slice(&v.to_le_bytes());
    }
    fn pad(d: &mut Vec<u8>, a: usize) {
        while d.len() % a != 0 {
            d.push(0);
        }
    }

    /// One block, one track: Y position spline 0 -> 2 (degree 1), static rotation, default scale.
    fn sample_anim() -> AnimData {
        let mut d = vec![0x45, 0x24, 0x0F, 0x00]; // quant: pos 16-bit, rot 40-bit; pos: spline Y + static Z
        put_u16(&mut d, 1); // items -> 2 control points
        d.push(1); // degree
        d.extend_from_slice(&[0, 0, 10, 10]); // knots
        pad(&mut d, 4);
        put_f32(&mut d, 0.0); // Y min
        put_f32(&mut d, 2.0); // Y max
        put_f32(&mut d, 5.0); // Z static
        put_u16(&mut d, 0);
        put_u16(&mut d, 65535);
        pad(&mut d, 4);
        let v: u64 = 2047 | (2047 << 12) | (2047 << 24) | (3 << 36);
        d.extend_from_slice(&v.to_le_bytes()[..5]);
        pad(&mut d, 4);
        AnimData {
            class: "hkaSplineCompressedAnimation".into(),
            duration: 10.0 / 30.0,
            tracks: 1,
            frames: 11,
            blocks: 1,
            max_frames_per_block: 256,
            frame_duration: 1.0 / 30.0,
            block_offsets: vec![0],
            data: d,
            root_motion: vec![[0.0; 4], [0.0, 0.0, 1.0, 0.0]],
            ..Default::default()
        }
    }

    #[test]
    fn decodes_and_samples_spline_track() {
        let c = Clip::from_data(&sample_anim()).unwrap();
        let mut pose = vec![Qs::default()];
        c.sample(5.0 / 30.0, &mut pose);
        assert!((pose[0].t[1] - 1.0).abs() < 1e-4, "{:?}", pose[0]);
        assert_eq!((pose[0].t[0], pose[0].t[2]), (0.0, 5.0));
        assert!((pose[0].q[3] - 1.0).abs() < 1e-5);
        assert_eq!(pose[0].s, [1.0; 3]);
        assert!((c.root_at(c.duration / 2.0)[2] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn rejects_corrupt_spline() {
        let mut a = sample_anim();
        a.data[6] = 40; // absurd degree
        assert!(Clip::from_data(&a).is_err());
    }

    #[test]
    fn affine_inverse_roundtrip_and_world_pose() {
        let x = Qs { t: [1.0, 2.0, 3.0], q: normalize_q([0.2, 0.3, 0.1, 0.9]), s: [1.0, 2.0, 1.0] };
        let m = qs_affine(&x);
        let p = flver::affine_point(&flver::affine_mul(&affine_inverse(&m), &m), [0.3, -0.7, 2.0]);
        assert!((p[0] - 0.3).abs() < 1e-4 && (p[1] + 0.7).abs() < 1e-4 && (p[2] - 2.0).abs() < 1e-4);
        let sk = Skeleton { parents: vec![-1, 0], ref_pose: vec![Qs { t: [0.0, 1.0, 0.0], ..Default::default() }; 2], ..Default::default() };
        let w = world_pose(&sk, &sk.ref_pose);
        assert_eq!(w[1][1][3], 2.0);
    }

    #[test]
    fn player_crossfades() {
        let mk = |y: f32| Clip {
            duration: 1.0,
            frame_duration: 1.0,
            frames: 2,
            raw: vec![Qs { t: [0.0, y, 0.0], ..Default::default() }; 2],
            tracks: 1,
            ..Default::default()
        };
        let clips = vec![mk(0.0), mk(10.0)];
        let sk = Skeleton { parents: vec![-1], ref_pose: vec![Qs::default()], bones: vec!["a".into()], ..Default::default() };
        let mut p = Player::default();
        p.play(0, true, 0.0);
        p.advance(0.1, &clips);
        p.play(1, false, 0.5);
        p.advance(0.25, &clips);
        let y = p.pose(&sk, &clips)[0].t[1];
        assert!((y - 5.0).abs() < 1e-3, "{y}");
        p.advance(1.0, &clips);
        assert!(p.finished(&clips));
        assert_eq!(p.pose(&sk, &clips)[0].t[1], 10.0);
    }

    #[test]
    fn requesting_the_playing_loop_every_frame_keeps_it_running() {
        let clip = Clip { duration: 1.0, frame_duration: 0.5, frames: 3, ..Default::default() };
        let clips = vec![clip.clone(), clip];
        let mut p = Player::default();
        p.play(0, true, 0.0);
        p.play(1, true, 0.2);
        for _ in 0..10 {
            p.advance(0.05, &clips);
            p.play(1, true, 0.2);
        }
        assert_eq!(p.clip, 1);
        assert!((p.time - 0.5).abs() < 1e-4, "loop must advance during and after the fade: {}", p.time);
        p.rate = 2.0;
        p.advance(0.1, &clips);
        assert!((p.time - 0.7).abs() < 1e-4, "rate scales playback: {}", p.time);
    }
}
