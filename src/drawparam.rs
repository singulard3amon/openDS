//! DrawParam: per-area fog and lighting banks (`{area}_FogBank`, `{area}_LightBank`, ...).
//!
//! Each area has a `.parambnd.dcx` of 64-row banks; MSB parts select rows via their
//! `fogID`/`lightID` entity fields. The archive names of the per-area BNDs are not in our
//! dictionary, so they are located by hash and verified by their inner file names.
use crate::{bnd3, dcx, param, vfs::Vfs};
use std::collections::HashMap;

pub const PARAMDEF_BND: &str = "/paramdef/paramdef.paramdefbnd.dcx";
pub const DEFAULT_BND: &str = "/param/drawparam/default_drawparam.parambnd.dcx";

/// Archive hashes of the per-area DrawParam BNDs (content-verified at load time).
const AREA_HASHES: [(&str, u32); 10] = [
    ("m10", 0x7b78113d),
    ("m11", 0x30ebad0a),
    ("m12", 0xe65f48d7),
    ("m13", 0x9bd2e4a4),
    ("m14", 0x51468071),
    ("m15", 0x06ba1c3e),
    ("m16", 0xbc2db80b),
    ("m17", 0x71a153d8),
    ("m18", 0x2714efa5),
    ("m99", 0xaa34b07a),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    pub begin: f32,
    pub end: f32,
    /// Maximum fog blend (0..1).
    pub max: f32,
    pub color: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Unit vector pointing *towards* the light.
    pub dir: [f32; 3],
    /// Colour already multiplied by intensity.
    pub color: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Env {
    pub fog: Fog,
    pub lights: [Light; 3],
    pub ambient_up: [f32; 3],
    pub ambient_down: [f32; 3],
    pub specular: Light,
    /// LightBank's environment diffuse colour (envDif_colR/G/B), its brightest channel 1: DS1's
    /// map shaders (FRPG_Phn_*Lit*_HemEnv, g_LightingType 3) multiply the lightmap by
    /// envCube(normal) x this colour x envDif_colA/100, then add the hemisphere ambient. Anor
    /// Londo's pieces are (255,170,120) and (255,170,140): its gold. The strength (colA, 30-500)
    /// is not applied yet: DS1 balances it by its HDR exposure, not implemented.
    pub env_dif: [f32; 3],
    /// The same row's env-diffuse light in full, as a six-colour ambient cube (+X -X +Y -Y +Z
    /// -Z): the default env cube's face means x envDif colour x colA/100. DS1's HemEnv shaders
    /// (characters and objects without a lightmap) light by this plus the hemisphere, with no
    /// directional light: the Asylum's bonfire row 32 has colA 0 (its base only the dim
    /// hemisphere), its collision rows a 5.0 directional that would blow the hero out.
    pub env_cube: [[f32; 3]; 6],
    /// ToneCorrectBank: the frame's colour correction (the Asylum: contrast 1.2).
    pub tone: Tone,
    /// ToneMapBank: the eye adaptation's target and speed.
    pub tone_map: ToneMap,
    /// Where the values came from (for logs).
    pub source: String,
}

/// ToneCorrectBank row: per-channel contrast (about mid grey) and brightness, then saturation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tone {
    pub contrast: [f32; 3],
    pub brightness: [f32; 3],
    pub saturation: f32,
}

impl Default for Tone {
    fn default() -> Self {
        Tone { contrast: [1.0; 3], brightness: [1.0; 3], saturation: 1.0 }
    }
}

pub fn tone_from_row(def: &param::ParamDef, data: &[u8]) -> Tone {
    let b = Bank { def, data };
    let pos = |v: f32| if v > 0.0 { v } else { 1.0 };
    Tone {
        contrast: ["R", "G", "B"].map(|c| pos(b.f(&format!("contrast{c}")))),
        brightness: ["R", "G", "B"].map(|c| pos(b.f(&format!("brightness{c}")))),
        saturation: b.f("saturation").max(0.0),
    }
}

/// ToneMapBank row: DS1's eye adaptation. FRPG_Fil_SampleLumInitial/Final take the frame's
/// log-mean luminance (Rec. 709 weights, ln of max(l, 1e-4)); FRPG_Fil_CalcAdaptedLum moves the
/// exposure towards `key / (clamp(l, min_lum, max_lum) + 0.001)` by `1 - 2^(-0.87439 x c54.x)`
/// each frame; the map shaders scale their colour by it (c135). Nearly every row is key 0.18,
/// lum 0.1-0.2/0.25, speed 1-3 (an exposure of 0.72-1.8); Anor Londo's row 20 is key 0.24.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToneMap {
    pub key: f32,
    pub min_lum: f32,
    pub max_lum: f32,
    pub speed: f32,
}

impl Default for ToneMap {
    fn default() -> Self {
        ToneMap { key: 0.18, min_lum: 0.1, max_lum: 0.25, speed: 1.0 }
    }
}

impl ToneMap {
    /// The exposure DS1 settles at for a frame of log-mean luminance `lum` (before exposure).
    pub fn target(&self, lum: f32) -> f32 {
        // A min above the max (the Asylum's cutscene rows 30/31) clamps to the max, as min(max()) does.
        self.key / (lum.max(self.min_lum).min(self.max_lum).max(0.0) + 0.001)
    }

    /// One step of `dt` seconds from `exposure` towards [`ToneMap::target`]. [?] c54.x taken as
    /// adaptSpeed x seconds: speed 1 closes half the gap in 1.1 s, speed 3 in 0.4 s.
    pub fn adapt(&self, exposure: f32, lum: f32, dt: f32) -> f32 {
        let a = 1.0 - (-0.87439 * self.speed.max(0.0) * dt.max(0.0)).exp2();
        exposure + a * (self.target(lum) - exposure)
    }
}

/// DS1's frame luminance (FRPG_Fil_SampleLumInitial/Final): the log-mean of each pixel's
/// Rec. 709 luminance, at least 1e-4, over RGBA8 pixels (alpha ignored); 0 for none.
pub fn log_mean_luminance(rgba: &[u8]) -> f32 {
    let (mut sum, mut n) = (0.0f64, 0usize);
    for p in rgba.chunks_exact(4) {
        let l = (0.2125 * p[0] as f32 + 0.7154 * p[1] as f32 + 0.0721 * p[2] as f32) / 255.0;
        sum += (l.max(1e-4) as f64).ln();
        n += 1;
    }
    if n == 0 { 0.0 } else { (sum / n as f64).exp() as f32 }
}

pub fn tone_map_from_row(def: &param::ParamDef, data: &[u8]) -> ToneMap {
    let b = Bank { def, data };
    let d = ToneMap::default();
    let pos = |v: f32, or: f32| if v > 0.0 { v } else { or };
    ToneMap { key: pos(b.f("grayKeyValue"), d.key), min_lum: b.f("minAdaptedLum").max(0.0), max_lum: pos(b.f("maxAdapredLum"), d.max_lum), speed: b.f("adaptSpeed").max(0.0) }
}

impl Default for Env {
    fn default() -> Self {
        let l = |d: [f32; 3], c: f32| Light { dir: d, color: [c; 3] };
        Env {
            fog: Fog { begin: 30.0, end: 400.0, max: 0.6, color: [0.45, 0.5, 0.58] },
            lights: [l(dir_from_deg(50.0, -40.0), 0.8), l(dir_from_deg(20.0, 180.0), 0.1), l(dir_from_deg(-20.0, 90.0), 0.1)],
            ambient_up: [0.4; 3],
            ambient_down: [0.25; 3],
            specular: l(dir_from_deg(30.0, 30.0), 0.4),
            env_dif: [1.0; 3],
            env_cube: [[0.0; 3]; 6],
            tone: Tone::default(),
            tone_map: ToneMap::default(),
            source: "built-in defaults".into(),
        }
    }
}

/// A ShadowBank row: DS1's shadow light, as its `FRPG_*Sdw` shaders use it (see `shadow.rs`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    /// Direction towards the light (lightDegRotX/Y read as LightBank's [`dir_from_deg`]). [?]
    /// Unconfirmed against the baked shadows; ShadowBank rows are not their area's LightBank sun
    /// (Firelink: shadow row 0 50, -40 and row 20 50, 160; LightBank rows 0 and 20 40, 75).
    pub to_light: [f32; 3],
    /// The shader's c122: in full shadow the light is scaled by 1 - k. [?] k = densityRatio x
    /// (1 - colour / 255), so full shadow at density 100 leaves the row's colour.
    pub k: [f32; 3],
    /// endDist and the fade: shadows fade out from fadeBeginDist over fadeDist from the eye
    /// (the shader's c121.y = their sum, c121.z = 1 / fadeDist: Firelink 30 + 10 = endDist).
    pub end: f32,
    pub fade_begin: f32,
    pub fade: f32,
    /// persedDepthOffset (m) [?]: the depth bias.
    pub bias: f32,
}

impl Default for Shadow {
    fn default() -> Shadow {
        Shadow { to_light: dir_from_deg(50.0, -40.0), k: [1.0; 3], end: 40.0, fade_begin: 30.0, fade: 10.0, bias: -0.03 }
    }
}

pub fn shadow_from_row(def: &param::ParamDef, data: &[u8]) -> Shadow {
    let b = Bank { def, data };
    let d = b.f("densityRatio") / 100.0;
    Shadow {
        to_light: dir_from_deg(b.f("lightDegRotX"), b.f("lightDegRotY")),
        k: [b.f("colR"), b.f("colG"), b.f("colB")].map(|c| d * (1.0 - c / 255.0)),
        end: b.f("endDist"),
        fade_begin: b.f("fadeBeginDist"),
        fade: b.f("fadeDist"),
        bias: b.f("persedDepthOffset"),
    }
}

/// A LightScatteringBank row: DS1's Hoffman-Preetham haze, which its map, object and water
/// shaders add after the fog (registers c104-c111). The row is the map
/// part's (MSB entity byte +6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scatter {
    /// sunRotX/Y: towards the sun, read as [`dir_from_deg`] (Darkroot's row 0, 30/-5, points at
    /// DS1's horizon glare in part 2 at 9:00). The shader's c111.xyz.
    pub to_sun: [f32; 3],
    /// distanceMul / 100: how fast the haze builds with distance (c111.w).
    pub dist: f32,
    /// sunR/G/B / 255 x sunA / 100: the light scattered in.
    pub sun: [f32; 3],
    /// lsHGg: Henyey-Greenstein's g, how tightly the glow gathers round the sun (c107).
    pub g: f32,
    /// lsBetaRay, lsBetaMie: Rayleigh's and Mie's coefficients' multipliers.
    pub ray: f32,
    pub mie: f32,
    /// blendCoef / 100: how much of the scattered result replaces the colour (c110.w).
    pub blend: f32,
    /// [?] reflectanceR/G/B / 255 multiplies what survives the extinction (c105.rgb) and
    /// reflectanceA / 100 the light scattered in (c105.w).
    pub refl: [f32; 3],
    pub refl_a: f32,
}

impl Default for Scatter {
    /// No haze (blend 0).
    fn default() -> Scatter {
        Scatter { to_sun: [0.0, 1.0, 0.0], dist: 1.0, sun: [0.0; 3], g: 0.0, ray: 0.0, mie: 0.0, blend: 0.0, refl: [1.0; 3], refl_a: 1.0 }
    }
}

pub fn scatter_from_row(def: &param::ParamDef, data: &[u8]) -> Scatter {
    let b = Bank { def, data };
    Scatter {
        to_sun: dir_from_deg(b.f("sunRotX"), b.f("sunRotY")),
        dist: b.f("distanceMul") / 100.0,
        sun: col(b.f("sunR"), b.f("sunG"), b.f("sunB"), b.f("sunA")),
        g: b.f("lsHGg"),
        ray: b.f("lsBetaRay"),
        mie: b.f("lsBetaMie"),
        blend: b.f("blendCoef") / 100.0,
        refl: [b.f("reflectanceR"), b.f("reflectanceG"), b.f("reflectanceB")].map(|c| c / 255.0),
        refl_a: b.f("reflectanceA") / 100.0,
    }
}

/// Hoffman and Preetham's Rayleigh coefficients (per metre) at 650, 570 and 475 nm.
pub const RAYLEIGH: [f32; 3] = [6.95e-6, 1.18e-5, 2.44e-5];

/// [?] What the engine adds to a row on its way to the shader, fitted to DS1's frames: `k`
/// scales the extinction (the distance unit, the coefficients' scale and the shader's log2(e)
/// squared folded together), `rho` is Mie's (grey) coefficient over Rayleigh's green one, `e`
/// the sun's intensity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScatterFit {
    pub k: f32,
    pub rho: f32,
    pub e: f32,
}

/// The shader's constants for one row ([`Scatter::consts`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScatterConsts {
    /// Extinction per metre: F = 2^(-beta x distance) (c104 x c111.w x the unit).
    pub beta: [f32; 3],
    /// 3 / (16 pi) x Rayleigh's share of the extinction (c108), 1 / (4 pi) x Mie's (c109).
    pub ray: [f32; 3],
    pub mie: [f32; 3],
    /// ((1 - g)^2, 1 + g^2, 2 g) (c107).
    pub hg: [f32; 3],
    /// The light scattered in (c106 x c105.w x c110.rgb).
    pub light: [f32; 3],
    pub refl: [f32; 3],
    pub blend: f32,
    pub to_sun: [f32; 3],
}

impl Scatter {
    /// DS1's formula (from FRPG_Water_Reflect's and the map shaders' bytecode), per channel:
    /// F = 2^(-beta d), cos = the view ray against `to_sun`, in = (ray (1 + cos^2) + mie hg.x
    /// (hg.y - hg.z cos)^-1.5) (1 - F) light, colour = lerp(colour, colour F refl + in, blend).
    pub fn consts(&self, fit: &ScatterFit) -> ScatterConsts {
        let pi = std::f32::consts::PI;
        let br = RAYLEIGH.map(|b| b * self.ray);
        let bm = RAYLEIGH[1] * fit.rho * self.mie;
        let sum = [0, 1, 2].map(|i| (br[i] + bm).max(1e-12));
        ScatterConsts {
            beta: sum.map(|s| s * self.dist * fit.k),
            ray: [0, 1, 2].map(|i| 3.0 / (16.0 * pi) * br[i] / sum[i]),
            mie: sum.map(|s| 1.0 / (4.0 * pi) * bm / s),
            hg: [(1.0 - self.g).powi(2), 1.0 + self.g * self.g, 2.0 * self.g],
            light: self.sun.map(|c| c * self.refl_a * fit.e),
            refl: self.refl,
            blend: self.blend,
            to_sun: self.to_sun,
        }
    }
}

/// Direction towards a light given DS1 pitch (X, positive = from above) and yaw (Y) in degrees.
pub fn dir_from_deg(x: f32, y: f32) -> [f32; 3] {
    let (x, y) = (x.to_radians(), y.to_radians());
    [-x.cos() * y.sin(), x.sin(), -x.cos() * y.cos()]
}

fn col(r: f32, g: f32, b: f32, a: f32) -> [f32; 3] {
    let k = a / 100.0 / 255.0;
    [r * k, g * k, b * k]
}

/// A row reader bound to one bank's paramdef.
struct Bank<'a> {
    def: &'a param::ParamDef,
    data: &'a [u8],
}

impl Bank<'_> {
    fn f(&self, name: &str) -> f32 {
        self.def.field(name).and_then(|i| self.def.read(self.data, i, 0)).map_or(0.0, |v| v.as_f32())
    }
    fn rgba(&self, suffix: &str) -> [f32; 3] {
        col(self.f(&format!("colR{suffix}")), self.f(&format!("colG{suffix}")), self.f(&format!("colB{suffix}")), self.f(&format!("colA{suffix}")))
    }
}

/// A FogBank row. Its paramdef names the fields: `degRotW` is the density (密度, percent; up
/// to 500 in Blighttown, taken here as the blend at `fogEndZ`, capped at full) and `colA` the
/// colour's multiplier (RGB倍率[%], as LightBank's intensities): the Asylum's white fogs are
/// 10-70%, so grey at a distance, not white.
pub fn fog_from_row(def: &param::ParamDef, data: &[u8]) -> Fog {
    let b = Bank { def, data };
    let max = b.f("degRotW") / 100.0;
    let k = if def.field("colA").is_some() { b.f("colA") / 100.0 } else { 1.0 };
    Fog {
        begin: b.f("fogBeginZ"),
        end: b.f("fogEndZ").max(b.f("fogBeginZ") + 1.0),
        max: if max > 0.0 { max.min(1.0) } else { 1.0 },
        color: [b.f("colR") / 255.0 * k, b.f("colG") / 255.0 * k, b.f("colB") / 255.0 * k],
    }
}

pub fn light_from_row(def: &param::ParamDef, data: &[u8]) -> ([Light; 3], [f32; 3], [f32; 3], Light) {
    let b = Bank { def, data };
    let l = |s: &str| Light { dir: dir_from_deg(b.f(&format!("degRotX{s}")), b.f(&format!("degRotY{s}"))), color: b.rgba(s) };
    ([l("_0"), l("_1"), l("_2")], b.rgba("_u"), b.rgba("_d"), l("_s"))
}

/// A LightBank row's envDif colour, normalised to its brightest channel (white when unset).
pub fn env_dif_from_row(def: &param::ParamDef, data: &[u8]) -> [f32; 3] {
    let b = Bank { def, data };
    let c = ["R", "G", "B"].map(|k| b.f(&format!("envDif_col{k}")).max(0.0));
    let m = c[0].max(c[1]).max(c[2]);
    if m > 0.0 { c.map(|v| v / m) } else { [1.0; 3] }
}

/// A LightBank row's env-diffuse light as an ambient cube ([`Env::env_cube`]) over the env
/// cube's face means `faces`.
pub fn env_cube_from_row(def: &param::ParamDef, data: &[u8], faces: &[[f32; 3]; 6]) -> [[f32; 3]; 6] {
    let b = Bank { def, data };
    let c = col(b.f("envDif_colR"), b.f("envDif_colG"), b.f("envDif_colB"), b.f("envDif_colA"));
    faces.map(|f| [f[0] * c[0], f[1] * c[1], f[2] * c[2]])
}

/// The most the three directional lights of a character's light may add up to (each one's
/// brightest channel). [?] Not DS1's: the Asylum's collision rows give characters 1.0 + 5.0 +
/// 2.0 and its cells 1.9, which clip the hero's armour white where part 1 (6:12, the cell;
/// screenshot 12.48.34, the courtyard) shows him mid brown; 2.0 matches those and keeps Anor Londo's
/// warm 2.4 + 0.8 sun (to 1.5 + 0.5). Fitted before the eye adaptation (`ToneMap`); checked
/// again with it (x1.19 in the Asylum): still not clipped.
pub const CHARACTER_LIGHT_SUM: f32 = 2.0;

/// `env` for the characters: its directionals scaled down together to [`CHARACTER_LIGHT_SUM`]
/// at most (their colours and balance kept).
pub fn character_light(env: &Env) -> Env {
    let mut e = env.clone();
    let total: f32 = e.lights.iter().map(|l| l.color.iter().fold(0.0f32, |a, &b| a.max(b))).sum();
    if total > CHARACTER_LIGHT_SUM {
        for l in &mut e.lights {
            l.color = l.color.map(|c| c * CHARACTER_LIGHT_SUM / total);
        }
    }
    e
}

/// DS1's default diffuse env cube (`/other/envlight.tpf`, EnvDif_def_000; EnvLightTexBank's
/// map-specific rows are all unused) as six face means; a flat 0.2 without it.
pub fn env_dif_faces(vfs: &Vfs) -> [[f32; 3]; 6] {
    static FACES: std::sync::OnceLock<Option<[[f32; 3]; 6]>> = std::sync::OnceLock::new();
    let read = || -> Option<[[f32; 3]; 6]> {
        let d = vfs.read("/other/envlight.tpf").ok()?;
        let t = crate::tpf::parse(&dcx::maybe_decompress(d).ok()?).ok()?;
        crate::dds::cube_face_means(&t.iter().find(|x| x.name.eq_ignore_ascii_case("EnvDif_def_000"))?.dds).ok()
    };
    FACES.get_or_init(read).unwrap_or([[0.2; 3]; 6])
}

/// A PointLightBank row: full light up to `begin` metres, none past `end`, `color` already
/// scaled by its intensity (colA, in percent: the Asylum's torches are 300).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointLight {
    pub begin: f32,
    pub end: f32,
    pub color: [f32; 3],
}

pub fn point_light_from_row(def: &param::ParamDef, data: &[u8]) -> PointLight {
    let b = Bank { def, data };
    let begin = b.f("dwindleBegin").max(0.0);
    PointLight { begin, end: b.f("dwindleEnd").max(begin + 0.1), color: b.rgba("") }
}

/// Loaded banks for one area: (bank name without prefix) -> param.
pub struct Banks {
    pub defs: HashMap<String, param::ParamDef>,
    pub params: HashMap<String, param::Param>,
    pub prefix: String,
    /// [`env_dif_faces`].
    pub env_faces: [[f32; 3]; 6],
}

fn basename(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

fn load_bnd(vfs: &Vfs, area: &str) -> Option<Vec<bnd3::File>> {
    let hash = AREA_HASHES.iter().find(|(a, _)| *a == area).map(|x| x.1);
    let raw = match hash {
        Some(h) => vfs.read_hash(h).ok(),
        None => None,
    };
    let files = raw.and_then(|r| dcx::maybe_decompress(r).ok()).and_then(|d| bnd3::parse(&d).ok());
    match files {
        Some(f) if f.iter().any(|x| basename(&x.name).to_lowercase().starts_with(&format!("{area}_"))) => Some(f),
        Some(_) => {
            crate::logln!("drawparam for {area}: archive entry did not contain {area}_* banks");
            None
        }
        None => {
            crate::logln!("drawparam for {area}: not found; trying default");
            vfs.read(DEFAULT_BND).and_then(dcx::maybe_decompress).and_then(|d| bnd3::parse(&d)).ok()
        }
    }
}

impl Banks {
    /// `map` like "m15_01_00_00", bank slot 0 (the one every map starts with).
    pub fn load(vfs: &Vfs, map: &str) -> Option<Banks> {
        Banks::load_slot(vfs, map, 0)
    }

    /// Bank slot `slot` of the map's area: "m15_1_LightBank" is Anor Londo's slot 1, the dark
    /// sky after Gwynevere (EMEVD `SetAreaDrawParamBankSlotIndex`); slot 0 has no number. The
    /// slot is not the map's block (m15_01 starts in slot 0).
    pub fn load_slot(vfs: &Vfs, map: &str, slot: u8) -> Option<Banks> {
        let area = map.get(..3)?;
        let defs: HashMap<String, param::ParamDef> = vfs
            .read(PARAMDEF_BND)
            .and_then(dcx::maybe_decompress)
            .and_then(|d| bnd3::parse(&d))
            .ok()?
            .into_iter()
            .filter_map(|f| {
                let n = basename(&f.name).trim_end_matches(".paramdef").to_string();
                param::parse_def(&f.data).ok().map(|d| (n, d))
            })
            .collect();
        let files = load_bnd(vfs, area)?;
        let names: Vec<String> = files.iter().map(|f| basename(&f.name).to_string()).collect();
        let specific = format!("{area}_{slot}_");
        let prefix = if slot > 0 && names.iter().any(|n| n.starts_with(&specific)) {
            specific
        } else if names.iter().any(|n| n == &format!("{area}_FogBank.param")) {
            format!("{area}_")
        } else if let Some(n) = names.iter().find(|n| n.ends_with("_FogBank.param")) {
            n.trim_end_matches("FogBank.param").to_string()
        } else {
            format!("{area}_")
        };
        let mut params = HashMap::new();
        for f in &files {
            let n = basename(&f.name);
            if let Some(bank) = n.strip_prefix(prefix.as_str()).and_then(|b| b.strip_suffix(".param")) {
                match param::parse(&f.data) {
                    Ok(p) => {
                        params.insert(bank.to_string(), p);
                    }
                    Err(e) => crate::logln!("{n}: {e}"),
                }
            }
        }
        crate::logln!("drawparam {map}: prefix {prefix}, banks {:?}", params.keys().collect::<Vec<_>>());
        Some(Banks { defs, params, prefix, env_faces: env_dif_faces(vfs) })
    }

    fn row(&self, bank: &str, id: i32) -> Option<(&param::ParamDef, &[u8])> {
        let def = self.defs.get(bank)?;
        let p = self.params.get(bank)?;
        let row = p.row(id).or_else(|| p.row(0))?;
        (row.data.len() >= def.row_size).then_some((def, &row.data[..]))
    }

    /// ShadowBank's rows by id (a missing row: row 0's).
    pub fn shadows(&self) -> Vec<Shadow> {
        let Some(p) = self.params.get("ShadowBank") else { return Vec::new() };
        let n = p.rows.iter().map(|r| r.id.max(0) as usize + 1).max().unwrap_or(0);
        (0..n).map(|i| self.row("ShadowBank", i as i32).map_or_else(Shadow::default, |(d, r)| shadow_from_row(d, r))).collect()
    }

    /// LightScatteringBank's rows by id (a missing row: no haze).
    pub fn scatters(&self) -> Vec<Scatter> {
        let Some(p) = self.params.get("LightScatteringBank") else { return Vec::new() };
        let n = p.rows.iter().map(|r| r.id.max(0) as usize + 1).max().unwrap_or(0);
        (0..n).map(|i| self.row("LightScatteringBank", i as i32).map_or_else(Scatter::default, |(d, r)| scatter_from_row(d, r))).collect()
    }

    /// PointLightBank row `id` (no fallback to row 0: a missing row is no light).
    pub fn point_light(&self, id: i32) -> Option<PointLight> {
        let def = self.defs.get("PointLightBank")?;
        let row = self.params.get("PointLightBank")?.row(id)?;
        (row.data.len() >= def.row_size).then(|| point_light_from_row(def, &row.data))
    }

    /// [`Banks::env`] with ToneCorrectBank row `tone` and ToneMapBank row `tone_map` (-1: the
    /// light's own row, as before).
    pub fn env_toned(&self, fog_id: i32, light_id: i32, tone: i32, tone_map: i32) -> Env {
        let mut e = self.env(fog_id, light_id);
        if tone >= 0 {
            if let Some((d, r)) = self.row("ToneCorrectBank", tone) {
                e.tone = tone_from_row(d, r);
            }
        }
        if tone_map >= 0 {
            if let Some((d, r)) = self.row("ToneMapBank", tone_map) {
                e.tone_map = tone_map_from_row(d, r);
            }
        }
        e
    }

    pub fn env(&self, fog_id: i32, light_id: i32) -> Env {
        let mut e = Env::default();
        let mut src = Vec::new();
        if let Some((d, r)) = self.row("FogBank", fog_id) {
            e.fog = fog_from_row(d, r);
            src.push(format!("{}FogBank[{fog_id}]", self.prefix));
        }
        if let Some((d, r)) = self.row("LightBank", light_id) {
            (e.lights, e.ambient_up, e.ambient_down, e.specular) = light_from_row(d, r);
            e.env_dif = env_dif_from_row(d, r);
            e.env_cube = env_cube_from_row(d, r, &self.env_faces);
            src.push(format!("{}LightBank[{light_id}]", self.prefix));
        }
        // The tone correction row goes with the light row (as the parts' light ids pick both).
        if let Some((d, r)) = self.row("ToneCorrectBank", light_id) {
            e.tone = tone_from_row(d, r);
        }
        // [?] The tone map row with it too, for lights no collision names (only the spawn
        // light, until the hero first stands on a collision, which carries its own row).
        if let Some((d, r)) = self.row("ToneMapBank", light_id) {
            e.tone_map = tone_map_from_row(d, r);
        }
        if !src.is_empty() {
            e.source = src.join(" + ");
        }
        e
    }
}

/// Convenience: environment for a map given the dominant part fog/light ids.
pub fn load_env(vfs: &Vfs, map: &str, fog_id: i32, light_id: i32) -> Env {
    let e = Banks::load(vfs, map).map(|b| b.env(fog_id, light_id)).unwrap_or_default();
    crate::logln!("env {map}: {} fog {:?}", e.source, e.fog);
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eye_adapts_as_ds1s_calc_adapted_lum() {
        let t = ToneMap { key: 0.18, min_lum: 0.1, max_lum: 0.25, speed: 1.0 };
        // In range the exposure is the key over the luminance (+0.001); outside it stops at the
        // clamp: dark frames at key/min (about 1.8), bright ones at key/max (about 0.72).
        assert!((t.target(0.18) - 0.18 / 0.181).abs() < 1e-5);
        assert!((t.target(0.01) - 0.18 / 0.101).abs() < 1e-5);
        assert!((t.target(5.0) - 0.18 / 0.251).abs() < 1e-5);
        // A min above the max (the Asylum's cutscene rows) clamps to the max, as min(max()) does.
        let odd = ToneMap { key: 0.25, min_lum: 0.4, max_lum: 0.25, speed: 10.0 };
        assert!((odd.target(0.0) - 0.25 / 0.251).abs() < 1e-5);
        // 1 - 2^(-0.87439 x speed x t): halfway after 1/0.87439 s at speed 1, there for good
        // after a minute; speed 0 (a Tomb row) holds the exposure.
        let to = t.target(0.05);
        assert!((t.adapt(1.0, 0.05, 1.0 / 0.87439) - (1.0 + to) / 2.0).abs() < 1e-4);
        assert!((ToneMap { speed: 3.0, ..t }.adapt(1.0, 0.05, 1.0 / (3.0 * 0.87439)) - (1.0 + to) / 2.0).abs() < 1e-4);
        assert!((t.adapt(1.0, 0.05, 60.0) - to).abs() < 1e-4);
        assert_eq!(ToneMap { speed: 0.0, ..t }.adapt(1.3, 0.05, 1.0), 1.3);
    }

    #[test]
    fn the_frame_luminance_is_ds1s_log_mean() {
        // A flat grey frame: its own luminance.
        assert!((log_mean_luminance(&[128, 128, 128, 255].repeat(16)) - 128.0 / 255.0).abs() < 1e-4);
        // Half black (floored at 1e-4), half white: the geometric mean, sqrt(1e-4 x 1) = 0.01,
        // where an arithmetic mean would say 0.5.
        let mut v = [0u8, 0, 0, 255].repeat(8);
        v.extend([255u8, 255, 255, 255].repeat(8));
        assert!((log_mean_luminance(&v) - 0.01).abs() < 1e-4);
        // Rec. 709 weights: green counts most, blue least; alpha is ignored.
        assert!((log_mean_luminance(&[0, 255, 0, 0]) - 0.7154).abs() < 1e-3);
        assert!((log_mean_luminance(&[0, 0, 255, 255]) - 0.0721).abs() < 1e-3);
        assert_eq!(log_mean_luminance(&[]), 0.0);
    }

    #[test]
    fn light_direction_convention() {
        let up = dir_from_deg(90.0, 0.0);
        assert!((up[1] - 1.0).abs() < 1e-6);
        let d = dir_from_deg(0.0, 0.0);
        assert!((d[2] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn character_lights_are_capped_together() {
        let with = |c: [f32; 3]| {
            let mut e = Env::default();
            for (l, v) in e.lights.iter_mut().zip(c) {
                l.color = [v, v * 0.9, v * 0.8];
            }
            e
        };
        // The Asylum's 1.0 + 5.0 + 2.0: scaled by 2/8, colours and balance kept.
        let a = character_light(&with([1.0, 5.0, 2.0]));
        assert!((a.lights[1].color[0] - 1.25).abs() < 1e-5 && (a.lights[1].color[2] - 1.0).abs() < 1e-5, "{:?}", a.lights);
        let sum: f32 = a.lights.iter().map(|l| l.color[0]).sum();
        assert!((sum - CHARACTER_LIGHT_SUM).abs() < 1e-5);
        // Dim rows are left alone, and the ambient and the rest never change.
        let d = with([0.7, 0.1, 0.2]);
        assert_eq!(character_light(&d), d);
        let b = with([2.4, 0.8, 0.0]);
        let c = character_light(&b);
        assert!((c.lights[0].color[0] - 1.5).abs() < 1e-5 && c.ambient_up == b.ambient_up && c.fog == b.fog);
    }

    #[test]
    fn colour_intensity() {
        let c = col(255.0, 0.0, 127.5, 50.0);
        assert!((c[0] - 0.5).abs() < 1e-6 && c[1] == 0.0 && (c[2] - 0.25).abs() < 1e-6);
    }

    /// Hoffman and Preetham's terms as DS1's shader takes them: with Rayleigh alone its share is
    /// 3 / (16 pi) on every channel and blue dies out first; Mie's share grows with its multiplier.
    #[test]
    fn scattering_constants_follow_hoffman_and_preetham() {
        let pi = std::f32::consts::PI;
        let fit = ScatterFit { k: 100.0, rho: 1.0, e: 5.0 };
        let s = Scatter { ray: 10.0, mie: 0.0, dist: 2.0, g: 0.5, sun: [0.4, 0.4, 0.5], refl_a: 1.0, blend: 0.78, ..Scatter::default() };
        let c = s.consts(&fit);
        assert!(c.ray.iter().all(|r| (r - 3.0 / (16.0 * pi)).abs() < 1e-6) && c.mie == [0.0; 3]);
        assert!((c.beta[2] - RAYLEIGH[2] * 10.0 * 2.0 * 100.0).abs() < 1e-6 && c.beta[2] > c.beta[1] && c.beta[1] > c.beta[0]);
        assert_eq!((c.hg, c.light, c.blend), ([0.25, 1.25, 1.0], [2.0, 2.0, 2.5], 0.78));
        let m = Scatter { mie: 1.0, ..s }.consts(&fit);
        assert!(m.mie[1] > 0.0 && m.ray[1] < c.ray[1] && m.beta[1] > c.beta[1]);
        // No in-scattered light without the reflectance's A.
        assert_eq!(Scatter { refl_a: 0.0, ..s }.consts(&fit).light, [0.0; 3]);
    }
}
