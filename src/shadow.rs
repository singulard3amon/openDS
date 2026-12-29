//! DS1's shadows, as its own shaders draw them (the game's `FRPG_*Sdw` `.fpo`/`.vpo`, decoded):
//!
//! - Casters (characters and the MSB parts flagged to cast; map pieces' shadows are baked into
//!   their lightmaps) are drawn into one map of [`MAP_SIZE`] texels, depth packed into RGB8
//!   ([`pack`]; the shader reads it back as `dot(rgb, (255/256, 255/65536, 255/16777216))`).
//! - A receiver takes its position x one light matrix (`FRPG_Phn_PIN_DL_Sdw.vpo` c137..c140),
//!   averages a 4x4 grid of depth tests at [`TAPS`] texels and fades it out with distance from
//!   the eye: shadow s = taps x sat((fadeBegin + fade - dist) / fade).
//! - The light it takes: `min(lightmap, 1 - s k)` on lightmapped surfaces (`…LitSdw_HemEnv`;
//!   so baked shade is not darkened twice), the env cube's light x `1 - s k` without one
//!   (`…___Sdw_HemEnv`); the hemisphere's light is never shadowed. k: ShadowBank's density and
//!   colour ([`crate::drawparam::Shadow::k`]).
//!
//! [?] DS1 fits its map to the view (a perspective shadow map: ShadowBank `persedDepthOffset`,
//! `calibulateFar`; the `Csd` shaders hold four cascades). Ours is one orthographic map around
//! the view's first [`MAX_REACH`] metres, snapped to whole texels so it doesn't crawl.

use crate::drawparam::Shadow;
use crate::math::{mul, Mat4};

/// The shadow map's side: DS1's taps sit at +-0.5 and +-1.5 texels of 1/2048 (+-0.000244,
/// +-0.000732 in `FRPG_Phn_Dif_________LitSdw_HemEnv`).
pub const MAP_SIZE: u32 = 2048;
/// The 4x4 grid of depth tests, in texels.
pub const TAPS: [f32; 4] = [-1.5, -0.5, 0.5, 1.5];
/// [?] How far from the eye our one map reaches (m). ShadowBank asks for 10..40 m in most areas
/// (Darkroot's row 0: 2000).
pub const MAX_REACH: f32 = 30.0;
/// [?] How far beyond the covered ground, towards the light, casters still count (m).
pub const CASTER_REACH: f32 = 40.0;

/// Depth (0..1) as DS1's shadow map stores it: base-256 digits in R, G, B.
pub fn pack(d: f32) -> [u8; 3] {
    let v = (d.clamp(0.0, 1.0) * 16_777_216.0).min(16_777_215.0) as u32;
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// The depth DS1's receivers read back (c2 = 255/256, 255/65536, 255/16777216 on rgb / 255).
pub fn unpack(rgb: [u8; 3]) -> f32 {
    rgb[0] as f32 / 256.0 + rgb[1] as f32 / 65_536.0 + rgb[2] as f32 / 16_777_216.0
}

/// One frame's shadow light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightView {
    /// World to the shadow map's clip space (X mirrored, as the scene's projection: the same
    /// faces stay front-facing).
    pub mvp: Mat4,
    /// World to the map's texture space (0..1) and depth (0..1): the receivers' matrix.
    pub tex: Mat4,
    /// The fade: shadows full to `fade_end - fade_len`, gone at `fade_end` (m from the eye).
    pub fade_end: f32,
    pub fade_len: f32,
    /// The depth bias in the map's depth units.
    pub bias: f32,
}

fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Mat4 {
    let mut m = [0.0; 16];
    m[0] = 2.0 / (r - l);
    m[5] = 2.0 / (t - b);
    m[10] = -2.0 / (f - n);
    m[12] = -(r + l) / (r - l);
    m[13] = -(t + b) / (t - b);
    m[14] = -(f + n) / (f - n);
    m[15] = 1.0;
    m
}

fn xform(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

/// The shadow light for a camera at `eye` looking along unit `dir` (vertical field of view
/// `fovy` radians, `aspect` width / height) under ShadowBank row `s`.
pub fn light_view(s: &Shadow, eye: [f32; 3], dir: [f32; 3], fovy: f32, aspect: f32) -> LightView {
    let reach = s.end.min(s.fade_begin + s.fade).clamp(1.0, MAX_REACH);
    // A sphere round the view's first `reach` metres: its size doesn't change as the camera
    // turns, so the snapped map doesn't swim.
    let half_h = reach * (fovy * 0.5).tan();
    let r = ((reach * 0.5).powi(2) + half_h.powi(2) * (1.0 + aspect * aspect)).sqrt();
    let c = [eye[0] + dir[0] * reach * 0.5, eye[1] + dir[1] * reach * 0.5, eye[2] + dir[2] * reach * 0.5];
    let l = s.to_light;
    let up = if l[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let view = crate::math::look_dir_up([0.0; 3], [-l[0], -l[1], -l[2]], up);
    let lc = xform(&view, c);
    let texel = 2.0 * r / MAP_SIZE as f32;
    let (x, y) = ((lc[0] / texel).round() * texel, (lc[1] / texel).round() * texel);
    // In front of the light is -z; the casters reach up to CASTER_REACH beyond the sphere.
    let (near, far) = (-lc[2] - r - CASTER_REACH, -lc[2] + r);
    let mut proj = ortho(x - r, x + r, y - r, y + r, near, far);
    proj[0] = -proj[0];
    proj[12] = -proj[12];
    let mvp = mul(&proj, &view);
    let bias_m: Mat4 = [0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.5, 0.5, 0.5, 1.0];
    let fade_end = (s.fade_begin + s.fade).min(reach);
    LightView { mvp, tex: mul(&bias_m, &mvp), fade_end, fade_len: s.fade.clamp(0.5, fade_end.max(0.5)), bias: s.bias.abs().max(0.02) / (far - near) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_depth_reads_back_as_ds1_reads_it() {
        for d in [0.0, 0.1, 0.333_333, 0.5, 0.75, 0.999_99] {
            let back = unpack(pack(d));
            assert!((back - d).abs() < 1e-6, "{d} -> {back}");
        }
        // A cleared map (white) is as far as can be.
        assert!(unpack([255; 3]) > 0.999_999);
    }

    /// The hero 4 m in front of the camera lands inside the map, nearer the light than the
    /// ground under him, and a point on the sunny side of him projects onto the ground beside.
    #[test]
    fn the_light_frustum_holds_the_view_and_points_from_the_light() {
        let s = Shadow { to_light: crate::drawparam::dir_from_deg(50.0, -40.0), ..Shadow::default() };
        let eye = [10.0, 2.0, 5.0];
        let dir = [0.0, -0.2, 1.0f32];
        let n = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        let dir = dir.map(|v| v / n);
        let v = light_view(&s, eye, dir, 43f32.to_radians(), 16.0 / 9.0);
        let at = |p: [f32; 3]| xform(&v.tex, p);
        let head = at([10.0, 1.8, 9.0]);
        let feet = at([10.0, 0.0, 9.0]);
        for q in [head, feet] {
            assert!(q.iter().all(|c| (0.0..=1.0).contains(c)), "{q:?}");
        }
        assert!(head[2] < feet[2], "the head is nearer the light");
        // The head's shadow falls where the light's ray through it meets the ground.
        let l = s.to_light;
        let t = 1.8 / l[1];
        let ground = at([10.0 - l[0] * t, 0.0, 9.0 - l[2] * t]);
        assert!((ground[0] - head[0]).abs() < 1e-4 && (ground[1] - head[1]).abs() < 1e-4, "{ground:?} vs {head:?}");
        // Firelink's row fades from 30 to 40 m; the map reaches 30.
        assert_eq!((v.fade_end, v.fade_len), (30.0, 10.0));
    }

    /// Turning the camera in place moves the map's texels by whole texels only.
    #[test]
    fn the_map_moves_by_whole_texels() {
        let s = Shadow::default();
        let a = light_view(&s, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], 0.75, 1.5);
        let b = light_view(&s, [0.013, 1.0, 0.007], [0.0, 0.0, 1.0], 0.75, 1.5);
        let p = [3.0, 0.0, 7.0];
        let (pa, pb) = (xform(&a.tex, p), xform(&b.tex, p));
        let texels = |d: f32| d * MAP_SIZE as f32;
        for k in 0..2 {
            let d = texels(pb[k] - pa[k]);
            assert!((d - d.round()).abs() < 0.02, "moved {d} texels");
        }
    }
}
