//! Stand-ins for DS1's FFX effects until the effect files can be played: what the map draws
//! for summon signs and bonfire fires, from the game's own effect textures where it can.
use crate::game::World;

/// Stand-ins for FFX effects, drawn with the map: summon signs (seen by a human hero only,
/// as in DS1), the fire of lit bonfires (position, size growing with the kindling), arrows
/// in flight (tail, head) and the glows of things to pick up.
pub struct Effects {
    pub signs: Vec<[f32; 3]>,
    pub fires: Vec<([f32; 3], f32)>,
    /// Every lit bonfire's base, usable or not: their light ([`bonfire_lights`]) stays while
    /// the fire is down for an enemy or a phantom, so a fight there doesn't black the room out.
    pub lit: Vec<[f32; 3]>,
    pub arrows: Vec<([f32; 3], [f32; 3])>,
    pub glows: Vec<([f32; 3], Glow)>,
    /// Bullets that are spells or breath (magic, fire, lightning): position, velocity, size
    /// (m) and element.
    pub orbs: Vec<Orb>,
    /// Readable floor messages: position and yaw.
    pub messages: Vec<([f32; 3], f32)>,
}

/// A spell or breath in flight: position, velocity (m/s), size (m) and element.
pub type Orb = ([f32; 3], [f32; 3], f32, Element);

/// How long an orb's trail is, in seconds of its flight (capped to [`ORB_TRAIL_MAX`] m).
pub const ORB_TRAIL_TIME: f32 = 0.06;
pub const ORB_TRAIL_MAX: f32 = 1.5;

/// What an orb is made of: its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Element {
    Magic,
    Fire,
    Lightning,
}

impl Element {
    /// A bullet attack's element: the largest of its magic, fire and lightning damage, if
    /// that outweighs the physical (an arrow stays an arrow).
    pub fn of(a: &crate::combat::Attack) -> Option<Element> {
        Element::of_look([a.phys, a.elem[0], a.elem[1], a.elem[2]])
    }

    /// [`Element::of`] from a damage profile [phys, magic, fire, lightning] (a bullet's
    /// `look`, its child's for a carrier such as Fireball's).
    pub fn of_look(look: [f32; 4]) -> Option<Element> {
        let [p, m, f, l] = look;
        let top = m.max(f).max(l);
        if top <= 0.0 || top < p {
            return None;
        }
        Some(if top == l { Element::Lightning } else if top == f { Element::Fire } else { Element::Magic })
    }

    /// Additive colours of the orb's halo and heart.
    pub fn colours(self) -> [[f32; 3]; 2] {
        match self {
            Element::Magic => [[0.3, 0.45, 1.0], [0.9, 1.05, 1.5]],
            Element::Fire => [[1.0, 0.42, 0.08], [1.6, 1.05, 0.45]],
            Element::Lightning => [[1.0, 0.85, 0.35], [1.7, 1.6, 1.2]],
        }
    }
}

/// [?] The colour of a lit bonfire's light: the RGBA (1.0, 0.588, 0.196, 0.863) in the bonfire
/// effects' type-40 block (FFX f0090001-4, unchanged by kindling; at 0x4fa4 in f0090001; the
/// same block holds other colours in 22 other effects, so it may be a glow and not the light).
/// It matches DS1's lit walls: Anor Londo's bonfire room is R:G:B 85:50:20 in part 3 at
/// 8:48:20, ours 80:51:27 with it, and 80:66:46 in a warm white (1.0, 0.86, 0.59).
pub const BONFIRE_LIGHT_COLOR: [f32; 3] = [1.0, 0.588, 0.196];
/// [?] Its strength, in PointLightBank colour units (the torches' rows are 1-3 x colour; the
/// renderer scales all of them alike): fitted to that Anor Londo room. With it the Burg
/// bonfire room's wall goes from 61 to 68 (DS1 89, part 1 at 32:38).
pub const BONFIRE_LIGHT_STRENGTH: f32 = 4.0;
/// [?] Its reach: full to 2 m, none past 7 m (as PointLightBank's dwindleBegin/End). Fitted
/// with the strength; the same as the warm row 6 that six of the nine areas carry and no map
/// places (m12, m14 and m17 have other rows 6, so no row is read).
pub const BONFIRE_LIGHT_REACH: (f32, f32) = (2.0, 7.0);
/// [?] How high over the bonfire's base the light sits (the flames' middle).
pub const BONFIRE_LIGHT_HEIGHT: f32 = 0.6;

/// The light of every lit bonfire (`lit`: their bases, as [`Effects::lit`]), over its fire.
/// [?] It stays at full while the fire is down (an enemy near, a phantom out): DS1's light
/// then is unknown, and switching it off would black a room out mid-fight.
pub fn bonfire_lights(lit: &[[f32; 3]]) -> Vec<([f32; 3], crate::drawparam::PointLight)> {
    let light = crate::drawparam::PointLight { begin: BONFIRE_LIGHT_REACH.0, end: BONFIRE_LIGHT_REACH.1, color: BONFIRE_LIGHT_COLOR.map(|c| c * BONFIRE_LIGHT_STRENGTH) };
    lit.iter().map(|&p| ([p[0], p[1] + BONFIRE_LIGHT_HEIGHT, p[2]], light)).collect()
}

/// What a pickup glow marks: an item (a treasure the hero can take, an enemy's drop) shines
/// white, the hero's bloodstain green.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glow {
    Item,
    Bloodstain,
}

pub fn effects(host: &crate::mapevent::Host, world: &World, flags: &crate::talk::Flags) -> Effects {
    let signs = if !world.progress.human || world.resting.is_some() { Vec::new() } else { host.signs.iter().map(|s| s.at).collect() };
    // A bonfire out of use (phantoms summoned, an enemy upon the hero) shrinks as if unlit.
    let usable = !host.bonfires_blocked(world);
    let fires = host
        .bonfires
        .iter()
        .filter(|b| usable && crate::event::flag(flags, b.flag))
        .filter_map(|b| Some((host.parts.get(b.object)?.0, 1.0 + 0.1 * (world.progress.kindle_level(b.flag, b.kindle) / 10) as f32)))
        .collect();
    let lit = host.bonfires.iter().filter(|b| crate::event::flag(flags, b.flag)).filter_map(|b| Some(host.parts.get(b.object)?.0)).collect();
    let orbs = world.bullets.iter().filter_map(|b| Element::of_look(b.def.look).map(|e| (b.pos, b.velocity(), (b.radius() * 2.5).clamp(0.7, 3.0), e))).collect();
    let arrows = world
        .bullets
        .iter()
        .filter(|b| Element::of_look(b.def.look).is_none())
        .filter_map(|b| {
            let v = b.velocity();
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            (l > 1e-3).then(|| ([0, 1, 2].map(|k| b.pos[k] - v[k] / l * ARROW_LEN), b.pos))
        })
        .collect();
    let mut glows: Vec<([f32; 3], Glow)> = (0..host.treasures.len()).filter(|&k| host.treasure_available(k, &world.params, flags)).map(|k| (host.treasures[k].pos, Glow::Item)).collect();
    glows.extend(world.drops.iter().map(|d| (d.pos, Glow::Item)));
    glows.extend(world.progress.bloodstain.map(|b| (b.pos, Glow::Bloodstain)));
    let messages = host.floor_messages.iter().filter(|m| m.visible).map(|m| (m.pos, m.yaw)).collect();
    Effects { signs, fires, lit, arrows, glows, orbs, messages }
}

/// The writing of a floor message, until its FFX can be played: an orange glow lying flat on
/// the floor along the message (1.6 x 0.6 m), a brighter core in it, slowly breathing.
pub const MESSAGE_GLOW: [[f32; 3]; 2] = [[1.1, 0.42, 0.1], [1.5, 0.65, 0.18]];

pub fn floor_message_glows(messages: &[([f32; 3], f32)], eye: [f32; 3], t: f32) -> Vec<Flame> {
    let mut out = Vec::new();
    for (k, &(p, yaw)) in messages.iter().enumerate() {
        if (p[0] - eye[0]).hypot(p[2] - eye[2]) > GLOW_DRAW_DIST {
            continue;
        }
        let (s, c) = yaw.sin_cos();
        let quad = |l: f32, d: f32| {
            let at = |x: f32, z: f32| [p[0] + c * x + s * z, p[1] + 0.08, p[2] - s * x + c * z];
            [at(-l, d), at(l, d), at(l, -d), at(-l, -d)]
        };
        let pulse = 0.85 + 0.15 * (t * 1.3 + k as f32 * 2.3).sin();
        let uv = [0.0, 0.0, 1.0, 1.0];
        let [halo, core] = MESSAGE_GLOW;
        out.push(Flame { tex: 2, corners: quad(0.8, 0.3), uv, tint: halo.map(|x| x * pulse) });
        out.push(Flame { tex: 2, corners: quad(0.45, 0.12), uv, tint: core.map(|x| x * pulse) });
    }
    out
}

/// Spells and breath in flight until their FFX can be played: a halo and a bright heart from
/// the soft glow texture in the element's colour, facing the eye, flickering, with a fading
/// trail of smaller glows behind it.
pub fn bullet_glows(orbs: &[Orb], eye: [f32; 3], t: f32) -> Vec<Flame> {
    let mut out = Vec::new();
    for (k, &(c, v, size, e)) in orbs.iter().enumerate() {
        let (dx, dz) = (c[0] - eye[0], c[2] - eye[2]);
        let d = (dx * dx + dz * dz).sqrt();
        if d > FIRE_DRAW_DIST {
            continue;
        }
        let r = if d > 1e-3 { [-dz / d, 0.0, dx / d] } else { [1.0, 0.0, 0.0] };
        let sprite = |s: f32| {
            let at = |x: f32, y: f32| [c[0] + r[0] * x, c[1] + y, c[2] + r[2] * x];
            [at(-s / 2.0, -s / 2.0), at(s / 2.0, -s / 2.0), at(s / 2.0, s / 2.0), at(-s / 2.0, s / 2.0)]
        };
        let flicker = 0.85 + 0.15 * (t * 23.0 + k as f32 * 1.7).sin();
        let [halo, heart] = e.colours();
        let uv = [0.0, 0.0, 1.0, 1.0];
        out.push(Flame { tex: 2, corners: sprite(size), uv, tint: halo.map(|x| x * flicker) });
        out.push(Flame { tex: 2, corners: sprite(size * 0.4), uv, tint: heart.map(|x| x * flicker) });
        let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if speed > 1e-3 {
            let len = (speed * ORB_TRAIL_TIME).min(ORB_TRAIL_MAX);
            for j in 1..=4 {
                let a = j as f32 / 4.0;
                let p = [0, 1, 2].map(|i| c[i] - v[i] / speed * len * a);
                let s = size * (0.6 - 0.35 * a);
                let at = |x: f32, y: f32| [p[0] + r[0] * x, p[1] + y, p[2] + r[2] * x];
                let corners = [at(-s / 2.0, -s / 2.0), at(s / 2.0, -s / 2.0), at(s / 2.0, s / 2.0), at(-s / 2.0, s / 2.0)];
                out.push(Flame { tex: 2, corners, uv, tint: halo.map(|x| x * flicker * (1.0 - a * 0.8)) });
            }
        }
    }
    out
}

/// Pickup glows farther than this from the eye are not drawn (m).
pub const GLOW_DRAW_DIST: f32 = 40.0;
/// Additive colours of a glow's halo and its bright heart, per kind.
pub const ITEM_GLOW: [[f32; 3]; 2] = [[0.6, 0.57, 0.45], [1.4, 1.35, 1.15]];
pub const BLOODSTAIN_GLOW: [[f32; 3]; 2] = [[0.08, 0.6, 0.15], [0.35, 1.4, 0.5]];

/// The pickup glows until their FFX can be played: a softly pulsing halo a little above the
/// ground, a bright heart in it and three motes rising out of it and fading, all from the soft
/// glow texture (`Flame::tex` 2), turned about the vertical to face the eye.
pub fn pickup_glows(glows: &[([f32; 3], Glow)], eye: [f32; 3], t: f32) -> Vec<Flame> {
    let mut out = Vec::new();
    for (k, &(p, kind)) in glows.iter().enumerate() {
        let (dx, dz) = (p[0] - eye[0], p[2] - eye[2]);
        let d = (dx * dx + dz * dz).sqrt();
        if d > GLOW_DRAW_DIST {
            continue;
        }
        let r = if d > 1e-3 { [-dz / d, 0.0, dx / d] } else { [1.0, 0.0, 0.0] };
        let sprite = |c: [f32; 3], s: f32| {
            let at = |x: f32, y: f32| [c[0] + r[0] * x, c[1] + y, c[2] + r[2] * x];
            [at(-s / 2.0, -s / 2.0), at(s / 2.0, -s / 2.0), at(s / 2.0, s / 2.0), at(-s / 2.0, s / 2.0)]
        };
        let [halo, heart] = match kind {
            Glow::Item => ITEM_GLOW,
            Glow::Bloodstain => BLOODSTAIN_GLOW,
        };
        let ph = k as f32 * 1.91;
        let pulse = 0.8 + 0.2 * (t * 2.6 + ph).sin();
        let c = [p[0], p[1] + 0.55, p[2]];
        let uv = [0.0, 0.0, 1.0, 1.0];
        out.push(Flame { tex: 2, corners: sprite(c, 0.9), uv, tint: halo.map(|x| x * pulse) });
        out.push(Flame { tex: 2, corners: sprite(c, 0.3), uv, tint: heart.map(|x| x * pulse) });
        for j in 0..3 {
            let a = (t / 1.6 + j as f32 / 3.0 + ph).fract();
            let off = 0.15 * (j as f32 * 2.1 + ph).sin();
            let m = [c[0] + r[0] * off, c[1] - 0.2 + a * 0.7, c[2] + r[2] * off];
            out.push(Flame { tex: 2, corners: sprite(m, 0.12), uv, tint: heart.map(|x| x * (1.0 - a) * 0.8) });
        }
    }
    out
}

/// An arrow's stand-in (its FFX, 150002 for Sen's traps, can't be played yet): a dark shaft
/// this long and wide (m), drawn in [`ARROW_COLOUR`].
pub const ARROW_LEN: f32 = 0.9;
pub const ARROW_WIDTH: f32 = 0.05;
pub const ARROW_COLOUR: [f32; 3] = [0.22, 0.16, 0.1];

/// Each arrow (tail, head) as a quad along its shaft, turned about the shaft to face the eye:
/// corners tail left, tail right, head right, head left.
pub fn arrow_quads(arrows: &[([f32; 3], [f32; 3])], eye: [f32; 3]) -> Vec<[[f32; 3]; 4]> {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    arrows
        .iter()
        .filter_map(|&(t, h)| {
            let mid = [0, 1, 2].map(|k| (t[k] + h[k]) / 2.0);
            let s = cross(sub(h, t), sub(eye, mid));
            let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
            (l > 1e-6).then(|| {
                let s = s.map(|x| x / l * ARROW_WIDTH / 2.0);
                let (a, b) = (|p: [f32; 3]| [p[0] - s[0], p[1] - s[1], p[2] - s[2]], |p: [f32; 3]| [p[0] + s[0], p[1] + s[1], p[2] + s[2]]);
                [a(t), b(t), b(h), a(h)]
            })
        })
        .collect()
}

/// One sprite of a bonfire's fire: its texture (0 the tall flame, 1 the flame flipbook, 2 the
/// glow), corners (bottom left, bottom right, top right, top left), UV rectangle [u0, v0, u1,
/// v1] (v0 at the top) and additive colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Flame {
    pub tex: usize,
    pub corners: [[f32; 3]; 4],
    pub uv: [f32; 4],
    pub tint: [f32; 3],
}

/// Fires farther than this from the eye are not drawn (m).
pub const FIRE_DRAW_DIST: f32 = 60.0;
/// The bonfire fire's textures in the common effects archive: the tall flame and the 4x4
/// flame flipbook.
pub const FIRE_TEXTURES: [&str; 2] = ["s00101", "s00100"];
/// Seconds one flipbook lick takes to rise and burn out.
pub const LICK_PERIOD: f32 = 0.9;

/// The bonfire fire until the FFX effects exist (DS1's is an engine effect, not in the map or
/// its scripts): the slender flame licking up the coiled sword (the reference walkthrough, part 1,
/// 12:37) from three swaying, flickering tall-flame sprites, four small licks from the
/// flipbook rising and fading at its foot, and a warm glow about the ash. Sprites turn about
/// the vertical to face the eye; `scale` is the kindling's growth.
pub fn bonfire_flames(fires: &[([f32; 3], f32)], eye: [f32; 3], t: f32) -> Vec<Flame> {
    let mut out = Vec::new();
    for (k, &(p, scale)) in fires.iter().enumerate() {
        let (dx, dz) = (p[0] - eye[0], p[2] - eye[2]);
        let d = (dx * dx + dz * dz).sqrt();
        if d > FIRE_DRAW_DIST {
            continue;
        }
        let r = if d > 1e-3 { [-dz / d, 0.0, dx / d] } else { [1.0, 0.0, 0.0] };
        let quad = |c: [f32; 3], w: f32, h: f32| {
            let at = |s: f32, y: f32| [c[0] + r[0] * s, c[1] + y, c[2] + r[2] * s];
            [at(-w / 2.0, 0.0), at(w / 2.0, 0.0), at(w / 2.0, h), at(-w / 2.0, h)]
        };
        let ph = k as f32 * 1.37;
        out.push(Flame { tex: 2, corners: quad([p[0], p[1] - 0.2 * scale, p[2]], 1.1 * scale, 0.9 * scale), uv: [0.0, 0.0, 1.0, 1.0], tint: [0.32, 0.13, 0.04] });
        for j in 0..3 {
            let f = ph + j as f32 * 2.09;
            let h = scale * (1.0 + 0.14 * (t * 5.3 + f).sin() + 0.07 * (t * 11.7 + 2.0 * f).sin());
            let w = scale * (0.17 + 0.03 * (t * 4.4 + f).sin());
            let sway = 0.025 * (t * 3.1 + f).sin();
            let b = 0.5 + 0.12 * (t * 7.9 + f).sin();
            out.push(Flame { tex: 0, corners: quad([p[0] + r[0] * sway, p[1] + 0.12, p[2] + r[2] * sway], w, h), uv: [0.0, 0.0, 1.0, 1.0], tint: [b, b * 0.58, b * 0.32] });
        }
        for j in 0..4 {
            let cyc = t / LICK_PERIOD + j as f32 / 4.0 + ph;
            let (n, a) = (cyc.floor(), cyc.fract());
            let cell = ((a * 16.0) as usize).min(15);
            let (u, v) = ((cell % 4) as f32 * 0.25, (cell / 4) as f32 * 0.25);
            let s = scale * 0.26 * (0.75 + 0.25 * a);
            let off = 0.05 * (n * 2.3 + j as f32 * 1.9).sin();
            let c = [p[0] + r[0] * off, p[1] + 0.1 + a * 0.45 * scale, p[2] + r[2] * off];
            out.push(Flame { tex: 1, corners: quad(c, s, s), uv: [u, v, u + 0.25, v + 0.25], tint: [0.42, 0.26, 0.14] });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// Each pickup glows: a halo, a heart and three motes, white for items and green for the
    /// bloodstain, facing the eye; nothing past the draw distance.
    #[test]
    fn pickups_glow_white_and_the_bloodstain_green() {
        use super::*;
        let glows = [([0.0, 0.0, 5.0], Glow::Item), ([2.0, 0.0, 5.0], Glow::Bloodstain), ([0.0, 0.0, 60.0], Glow::Item)];
        let s = pickup_glows(&glows, [0.0, 1.6, 0.0], 0.0);
        assert_eq!(s.len(), 10, "five sprites each for the two near ones");
        assert!(s.iter().all(|f| f.tex == 2 && f.corners.iter().all(|c| (c[2] - 5.0).abs() < 1e-3 || (c[0] - 2.0).abs() < 0.5)), "upright, facing the eye");
        let (item, blood) = (&s[0], &s[5]);
        assert!(item.tint[0] > 0.3 && item.tint[1] > 0.3 && item.tint[2] > 0.25, "white: {:?}", item.tint);
        assert!(blood.tint[1] > 3.0 * blood.tint[0] && blood.tint[1] > 3.0 * blood.tint[2], "green: {:?}", blood.tint);
        assert!(item.corners[0][1] > 0.0, "above the ground");
    }

    #[test]
    fn an_arrow_is_a_thin_shaft_facing_the_eye() {
        let q = super::arrow_quads(&[([0.0, 1.0, 0.0], [0.0, 1.0, -0.9])], [3.0, 1.0, -0.45]);
        assert_eq!(q.len(), 1);
        let [a, b, c, d] = q[0];
        let w = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!((w - super::ARROW_WIDTH).abs() < 1e-5, "width {w}");
        assert!((c[2] + 0.9).abs() < 1e-5 && (d[2] + 0.9).abs() < 1e-5 && a[2].abs() < 1e-5, "along the shaft");
        assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() > 0.04, "seen from the side, it spreads up and down");
    }

    use super::*;

    /// Fire on the bonfires (a stand-in for DS1's FFX flames): eight sprites a lit bonfire (glow, three
    /// tall flames, four licks), turned to the eye, rising from the ash; the licks step through
    /// the flipbook's 16 cells as they rise; nothing past the draw distance.
    #[test]
    fn bonfire_fire_faces_the_eye_and_flickers() {
        let fire = [([0.0, 0.0, 0.0], 1.0)];
        let eye = [0.0, 1.5, -5.0];
        let a = bonfire_flames(&fire, eye, 0.0);
        assert_eq!(a.len(), 8);
        assert_eq!(a.iter().map(|f| f.tex).collect::<Vec<_>>(), vec![2, 0, 0, 0, 1, 1, 1, 1]);
        for f in &a {
            // Bottom edge across the line of sight (the eye looks along +z).
            let e = [f.corners[1][0] - f.corners[0][0], f.corners[1][2] - f.corners[0][2]];
            assert!(e[1].abs() < 1e-5 && e[0].abs() > 0.05, "{f:?}");
            assert!(f.corners[2][1] > f.corners[1][1], "upright");
            assert!(f.uv.iter().all(|&u| (0.0..=1.0).contains(&u)));
        }
        let tall = |t: f32| bonfire_flames(&fire, eye, t)[1].corners[2][1];
        assert!((tall(0.0) - tall(0.4)).abs() > 0.01, "the flame flickers");
        let cells: std::collections::HashSet<_> = (0..40).map(|k| bonfire_flames(&fire, eye, k as f32 * LICK_PERIOD / 40.0)[4].uv[..2].iter().map(|v| (v * 4.0) as i32).collect::<Vec<_>>()).collect();
        assert!(cells.len() >= 12, "licks play the flipbook: {cells:?}");
        assert!(bonfire_flames(&fire, [FIRE_DRAW_DIST + 1.0, 0.0, 0.0], 0.0).is_empty());
    }

    /// Only lit bonfires burn (their RegisterBonfire flag), larger when kindled; summon signs
    /// show to a human hero only.
    #[test]
    fn effects_follow_lit_flags_kindling_and_humanity() {
        let mut host = crate::mapevent::Host::default();
        host.parts = vec![([1.0, 2.0, 3.0], [0.0; 3], [0.0; 3])];
        host.bonfires.push(crate::mapevent::Bonfire { flag: 11020992, object: 0, dist: 2.0, kindle: 10 });
        host.signs.push(crate::mapevent::SummonSign { npc: 6540, at: [5.0, 0.0, 0.0], summon_flag: 1, dismiss_flag: 2, kind: 0 });
        let mut w = World::new(crate::gameparam::GameParams::default(), 30.0);
        let mut flags = crate::talk::Flags::new();
        w.progress.human = false;
        let fx = effects(&host, &w, &flags);
        assert!(fx.fires.is_empty() && fx.signs.is_empty(), "unlit, hollow");
        flags.insert(11020992, true);
        w.progress.human = true;
        let fx = effects(&host, &w, &flags);
        assert_eq!((fx.fires, fx.signs), (vec![([1.0, 2.0, 3.0], 1.1)], vec![[5.0, 0.0, 0.0]]));
        assert_eq!(fx.lit, vec![[1.0, 2.0, 3.0]]);
        // A phantom out: the fire is down, its light stays.
        host.phantoms.push(crate::mapevent::SummonSign { npc: 6540, at: [5.0, 0.0, 0.0], summon_flag: 1, dismiss_flag: 2, kind: 0 });
        let fx = effects(&host, &w, &flags);
        assert!(fx.fires.is_empty(), "fire down while a phantom is out");
        assert_eq!(fx.lit, vec![[1.0, 2.0, 3.0]], "light stays");
    }

    /// A lit bonfire lights its room: one light per fire, over it, in the bonfire's colour at
    /// its strength and reach.
    #[test]
    fn each_fire_casts_the_bonfire_light() {
        let lit = [[1.0, 2.0, 3.0], [10.0, 0.0, 0.0]];
        let l = bonfire_lights(&lit);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].0, [1.0, 2.0 + BONFIRE_LIGHT_HEIGHT, 3.0]);
        assert_eq!((l[0].1.begin, l[0].1.end), (2.0, 7.0));
        assert_eq!(l[0].1.color, [4.0, 0.588 * 4.0, 0.196 * 4.0]);
        assert!(bonfire_lights(&[]).is_empty());
    }
}
