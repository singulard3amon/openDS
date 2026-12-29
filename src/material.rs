//! Material classification: turns an MTD (plus its file name) into the render state the
//! engine needs: blend class, lighting, sky flag, texture scrolling.
use crate::{bnd3, dcx, mtd, vfs::Vfs};
use std::collections::HashMap;

pub const MTD_BND: &str = "/mtd/mtd.mtdbnd.dcx";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Blend {
    Opaque,
    /// Alpha test (cut-out), drawn with the opaque pass.
    AlphaTest,
    /// Alpha blended, sorted back to front.
    Alpha,
    Water,
    Add,
    Mul,
}

impl Blend {
    /// `g_BlendMode` values. 32+ are the light-scattering variants of 0..9.
    pub fn from_mode(mode: i32) -> Blend {
        match mode % 32 {
            0 => Blend::Opaque,
            1 => Blend::AlphaTest,
            2 => Blend::Alpha,
            3 | 9 => Blend::Water,
            4 | 7 => Blend::Add,
            5 | 6 | 8 => Blend::Mul,
            _ => Blend::Opaque,
        }
    }
    pub fn is_blended(self) -> bool {
        !matches!(self, Blend::Opaque | Blend::AlphaTest)
    }
}

/// DS1's water (`FRPG_Water_*` shaders): its MTD's parameters. The pixel
/// shader (FRPG_Water_Reflect____.fpo) takes them in the MTD's order as c124-c132, the height
/// map pass (FRPG_Water_HeightMap) the layers as c134 (blend), c141 (scale), c246-248 (scroll).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Water {
    /// `g_WaterColor`: the colour the scene under the water is tinted to (rgb), and how far (a,
    /// times the vertex alpha). Darkroot's lake 0.04, Firelink's 0.25, the Burg's sewer 0.2.
    pub color: [f32; 4],
    /// `g_FresnelPow`, `g_FresnelBias`, `g_FresnelScale`: the reflection's share,
    /// (Bias + (1 - Bias) (1 - n.v)^Pow) x Scale (Darkroot's lake: 0.63 looking down, 0.9 edge-on).
    pub fresnel: [f32; 3],
    /// `g_FresnelColor`: multiplies the reflection.
    pub fresnel_color: [f32; 3],
    /// `g_WaterWaveHeight`: how high the waves (how far their normals tilt).
    pub wave_height: f32,
    /// `g_SpecularPower`: the sun's glint on the waves (100 on all).
    pub specular_power: f32,
    /// `g_ReflectBand`: how far the waves shift where the mirrored scene is read (screen
    /// units per unit of the wave normal's x and z; FRPG_Water_Reflect's c124).
    pub reflect_band: f32,
    /// `g_WaterFadeBegin`: at the shores, a vertex alpha under it fades the water out.
    pub fade_begin: f32,
    /// `g_TileScale_0..2`, `g_TileBlend_0..2`, `g_TexScroll_0..2`: three scrolling layers of the
    /// height texture (`g_Bumpmap`): uv0 x scale + scroll x time, red channel x blend, summed.
    /// (The Burg's A10_01_Water[B] gives two scales a layer; the pass takes one, c141.xyz: the first.)
    pub tile_scale: [f32; 3],
    pub tile_blend: [f32; 3],
    pub scroll: [[f32; 2]; 3],
}

impl Default for Water {
    /// [?] For water without an MTD (classified by name): Firelink's lake's. All 47 of DS1's
    /// water MTDs carry every parameter.
    fn default() -> Self {
        Water {
            color: [0.04, 0.08, 0.07, 0.25],
            fresnel: [3.0, 0.1, 1.0],
            fresnel_color: [1.0; 3],
            wave_height: 1.0,
            specular_power: 100.0,
            reflect_band: 0.08,
            fade_begin: 0.8,
            tile_scale: [4.0, 2.4, 1.5],
            tile_blend: [0.1; 3],
            scroll: [[0.1, 0.07], [0.0, -0.1], [-0.1, 0.07]],
        }
    }
}

impl Water {
    pub fn from_mtd(m: &mtd::Mtd) -> Water {
        let mut w = Water::default();
        let f = |k: &str, n: usize| m.floats(k).filter(|v| v.len() >= n && v[..n].iter().all(|x| x.is_finite()));
        let one = |k: &str, d: f32| f(k, 1).map_or(d, |v| v[0]);
        if let Some(c) = f("g_WaterColor", 4) {
            w.color = [c[0], c[1], c[2], c[3]];
        }
        w.fresnel = [one("g_FresnelPow", w.fresnel[0]), one("g_FresnelBias", w.fresnel[1]), one("g_FresnelScale", w.fresnel[2])];
        if let Some(c) = f("g_FresnelColor", 3) {
            w.fresnel_color = [c[0], c[1], c[2]];
        }
        w.wave_height = one("g_WaterWaveHeight", w.wave_height);
        w.specular_power = one("g_SpecularPower", w.specular_power);
        w.reflect_band = one("g_ReflectBand", w.reflect_band);
        w.fade_begin = one("g_WaterFadeBegin", w.fade_begin);
        for k in 0..3 {
            w.tile_scale[k] = one(&format!("g_TileScale_{k}"), w.tile_scale[k]);
            w.tile_blend[k] = one(&format!("g_TileBlend_{k}"), w.tile_blend[k]);
            if let Some(s) = f(&format!("g_TexScroll_{k}"), 2) {
                w.scroll[k] = [s[0], s[1]];
            }
        }
        w
    }

    /// The share of reflection at `ndv` (the cosine between the wave's normal and the eye):
    /// (Bias + (1 - Bias) (1 - n.v)^Pow) x Scale, and all of it seen from below.
    pub fn fresnel_at(&self, ndv: f32) -> f32 {
        let [pow, bias, scale] = self.fresnel;
        let p = if ndv > 0.0 { (1.0 - ndv).max(1e-4).powf(pow) } else { 1.0 };
        ((bias + (1.0 - bias) * p) * scale).clamp(0.0, 1.0)
    }

    /// One colour channel `c` of DS1's water over `behind` (FRPG_Water_Reflect____.fpo):
    /// lerp(R', fog(lerp(R', reflection, fresnel) x vertex colour), shore), R' = lerp(behind,
    /// WaterColor, its alpha x the vertex alpha `va`), shore = min(FadeBegin, va) / FadeBegin.
    pub fn over(&self, c: usize, behind: f32, reflection: f32, fresnel: f32, va: f32, vc: f32, fog: f32, fog_col: f32) -> f32 {
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let r = lerp(behind, self.color[c], (self.color[3] * va).clamp(0.0, 1.0));
        let shore = (self.fade_begin.min(va) / self.fade_begin.max(1e-3)).clamp(0.0, 1.0);
        lerp(r, lerp(lerp(r, reflection, fresnel) * vc, fog_col, fog), shore)
    }

    /// [`Water::over`] as the map shader draws it, blended over the frame so far: `behind x k +
    /// s` (k and s for channel `c`; the shader's `kr`, `al` = 1 - k and `s`).
    pub fn blend(&self, c: usize, reflection: f32, fresnel: f32, va: f32, vc: f32, fog: f32, fog_col: f32) -> (f32, f32) {
        let a = (self.color[3] * va).clamp(0.0, 1.0);
        let shore = (self.fade_begin.min(va) / self.fade_begin.max(1e-3)).clamp(0.0, 1.0);
        let kr = (1.0 - shore) + shore * (1.0 - fog) * vc * (1.0 - fresnel);
        (kr * (1.0 - a), kr * a * self.color[c] + shore * (1.0 - fog) * vc * fresnel * reflection + shore * fog * fog_col)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatInfo {
    pub blend: Blend,
    /// Receives scene lighting (`g_LightingType` != 0).
    pub lit: bool,
    /// Sky dome: drawn around the camera, no fog, no depth write.
    pub sky: bool,
    /// UV scroll speed (units per second) for uv0.
    pub scroll: [f32; 2],
    pub has_bump: bool,
    pub has_specular: bool,
    pub has_lightmap: bool,
    /// Fog gate surface: a dim, drifting white mist drawn additively instead of a texture.
    pub fog_wall: bool,
    /// The diffuse texture's brightness: the MTD's `g_DiffuseMapColorPower` on the standard
    /// Phong shaders (`FRPG_Phn_*`) and their NormalToAlpha kin (trees, shafts, mist): 0.6 on
    /// map pieces and trees, 0.5 on characters and armour, 2-4 on glowing lava and crystals, 7
    /// on the Burg and Firelink sky (its texture is dark, mean 35 of 255; part 1 at 13:00 shows
    /// it near white). DS1's deformable grounds (`FRPG_Snow*`) take theirs too: 0.6 for snow and
    /// ash, 0.2 for Blighttown's swamp and tar. Water (0.0) and ghosts keep 1.0 [?].
    pub diffuse_power: f32,
    /// The MTD's `g_DiffuseMapColor`, which DS1 multiplies in with the power on the same
    /// shaders: white on most, but the waterfalls are tinted blue (0.65, 0.76, 1.0), mist a
    /// little green, light shafts warm, the Painted World's sky green-grey (0.47, 0.59, 0.53),
    /// and the Burg's additive background clouds black (they add nothing).
    pub diffuse_color: [f32; 3],
    /// `FRPG_NormalToAlpha` materials (billboard trees, light shafts, mist): the MTD's
    /// `Normal2Alpha_MinAngle`/`MaxAngle` in radians. Seen at `MaxAngle` or more squarely
    /// they show whole, fading out towards `MinAngle` between the normal and the view
    /// (trees 80-90 degrees, mist 60-90), so cards and sheets vanish edge-on.
    pub normal_to_alpha: Option<(f32, f32)>,
    /// The Phong shaders DS1 draws map pieces and objects with are all `FRPG_Phn_ColDif*`:
    /// the vertex colour multiplies the diffuse. It is mostly white, but darkens corners and
    /// tints whole layers: the Asylum's storm clouds are white textures on black and grey
    /// vertices (part 1 at 11:20: a dark sky), and on blended surfaces the vertex alpha fades
    /// mist, decals and light shafts out at their edges (the NormalToAlpha family too: its
    /// colours are near white, but 95% of the shafts' vertices fade their alpha).
    pub vertex_color: bool,
    /// An `FRPG_Phn_*` (Phong) shader: without a lightmap DS1 lights it by HemEnv, the
    /// env-diffuse cube plus the hemisphere, no directional light (`Env::env_cube`). Water,
    /// snow, NormalToAlpha cards and ghosts have shaders of their own.
    pub hem_env: bool,
    /// Water: its own shader's parameters (its layers scroll, not uv0: `scroll` is zero).
    pub water: Option<Water>,
}

impl Default for MatInfo {
    fn default() -> Self {
        MatInfo { blend: Blend::Opaque, lit: true, sky: false, scroll: [0.0; 2], has_bump: false, has_specular: false, has_lightmap: false, fog_wall: false, diffuse_power: 1.0, diffuse_color: [1.0; 3], normal_to_alpha: None, vertex_color: false, hem_env: false, water: None }
    }
}

fn base_name(mtd_path: &str) -> String {
    mtd_path.rsplit(['\\', '/']).next().unwrap_or(mtd_path).to_lowercase()
}

/// Classify by MTD contents where available, falling back to DS1 naming conventions
/// (`[D]`/`[DSB]`/`[L]` slots, `_Alp`, `_Edge`, `_Add`, `[We]`, `Sky`).
pub fn classify(mtd_path: &str, m: Option<&mtd::Mtd>) -> MatInfo {
    let name = base_name(mtd_path);
    let stem = name.trim_end_matches(".mtd");
    let slots = stem.split(['[', ']']).skip(1).step_by(2).collect::<Vec<_>>().join("");
    let mut i = MatInfo {
        has_bump: slots.contains('b'),
        has_specular: slots.contains('s'),
        has_lightmap: stem.contains("[l]") || slots.contains('l'),
        sky: stem.contains("sky"),
        ..Default::default()
    };
    let by_name = if stem.contains("water") || slots.contains('w') {
        Blend::Water
    } else if stem.ends_with("add") {
        Blend::Add
    } else if stem.ends_with("edge") {
        Blend::AlphaTest
    } else if stem.ends_with("alp") {
        Blend::Alpha
    } else {
        Blend::Opaque
    };
    i.blend = by_name;
    if let Some(m) = m {
        if let Some(mode) = m.int("g_BlendMode") {
            i.blend = Blend::from_mode(mode);
        }
        if let Some(l) = m.int("g_LightingType") {
            i.lit = l != 0;
        }
        if let Some(s) = m.floats("g_TexScroll_0") {
            if s.len() >= 2 && s.iter().all(|v| v.is_finite()) {
                i.scroll = [s[0], s[1]];
            }
        }
        let has = |t: &str| m.textures.iter().any(|x| x.eq_ignore_ascii_case(t));
        i.has_bump |= has("g_Bumpmap");
        i.has_specular |= has("g_Specular");
        i.has_lightmap |= has("g_Lightmap");
    } else if slots.contains('n') {
        i.lit = false;
    }
    // DS1's deformable grounds (FRPG_Snow: snow, ash, Blighttown's swamp, tar, slime) share
    // water's blend mode 3, but are opaque ground (part 1's Asylum snow is solid).
    let shader = m.map(|m| m.shader.rsplit(['\\', '/']).next().unwrap_or("").to_string()).unwrap_or_default();
    if shader.starts_with("FRPG_Snow") {
        i.blend = Blend::Opaque;
    }
    // Skies are self-lit regardless of what the MTD says.
    if i.sky {
        i.lit = false;
    }
    let spec = |m: &mtd::Mtd| m.shader.rsplit(['\\', '/']).next().unwrap_or("").to_string();
    i.vertex_color = m.is_some_and(|m| spec(m).starts_with("FRPG_Phn_Col") || spec(m).starts_with("FRPG_NormalToAlpha"));
    i.hem_env = m.is_some_and(|m| spec(m).starts_with("FRPG_Phn_"));
    // DS1's water shaders, FRPG_Water_Reflect and _Env (not the splash effect's WaterWaveSfx).
    if i.blend == Blend::Water {
        i.water = match m {
            Some(m) if spec(m).starts_with("FRPG_Water_") => Some(Water::from_mtd(m)),
            Some(_) => None,
            None => Some(Water::default()),
        };
        if i.water.is_some() {
            i.scroll = [0.0; 2];
        }
    }
    if let Some(m) = m.filter(|m| ["FRPG_Phn_", "FRPG_NormalToAlpha", "FRPG_Snow"].iter().any(|s| spec(m).starts_with(s))) {
        if let Some(p) = m.floats("g_DiffuseMapColorPower").and_then(|f| f.first().copied()).filter(|p| p.is_finite() && *p >= 0.0) {
            i.diffuse_power = p;
        }
        if let Some(c) = m.floats("g_DiffuseMapColor").filter(|c| c.len() >= 3 && c[..3].iter().all(|x| x.is_finite() && *x >= 0.0)) {
            i.diffuse_color = [c[0], c[1], c[2]];
        }
        let angle = |k: &str| m.floats(k).and_then(|f| f.first().copied()).filter(|a| a.is_finite());
        if let (true, Some(lo), Some(hi)) = (spec(m).starts_with("FRPG_NormalToAlpha"), angle("g_Normal2Alpha_MinAngle"), angle("g_Normal2Alpha_MaxAngle")) {
            if lo > hi {
                i.normal_to_alpha = Some((lo.to_radians(), hi.to_radians()));
            }
        }
    }
    i
}

/// All MTDs from the game's MTD archive, keyed by lowercase file name.
#[derive(Debug, Default)]
pub struct Library {
    pub mtds: HashMap<String, mtd::Mtd>,
}

impl Library {
    pub fn load(vfs: &Vfs) -> Library {
        let mut lib = Library::default();
        let files = vfs.read(MTD_BND).and_then(dcx::maybe_decompress).and_then(|d| bnd3::parse(&d));
        match files {
            Ok(files) => {
                for f in files {
                    match mtd::parse(&f.data) {
                        Ok(m) => {
                            lib.mtds.insert(base_name(&f.name), m);
                        }
                        Err(e) => crate::logln!("mtd {}: {e}", f.name),
                    }
                }
            }
            Err(e) => crate::logln!("{MTD_BND}: {e} (materials fall back to name rules)"),
        }
        crate::logln!("material library: {} MTDs", lib.mtds.len());
        lib
    }

    pub fn info(&self, mtd_path: &str) -> MatInfo {
        let m = self.mtds.get(&base_name(mtd_path));
        if m.is_none() && !mtd_path.is_empty() {
            crate::logln!("MTD {mtd_path} not in library; classified by name");
        }
        classify(mtd_path, m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader's blend (behind x k + s) is DS1's lerps exactly, for every input, and the
    /// fresnel runs from Bias x Scale (looking down) to Scale (edge-on): Darkroot's 0.63-0.9.
    #[test]
    fn water_blend_is_ds1s_lerps() {
        let lake = Water { color: [0.67, 0.5, 0.3, 0.6], fresnel: [10.0, 0.7, 0.9], fade_begin: 0.8, ..Water::default() };
        for c in 0..3 {
            for &(behind, refl, fr, va, vc, fog, fc) in &[(0.2, 0.6, 0.63, 1.0, 1.0, 0.0, 0.1), (0.9, 0.1, 0.9, 0.3, 0.5, 0.4, 0.7), (0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.2), (0.5, 0.5, 1.0, 0.8, 0.9, 0.2, 0.0)] {
                let (k, s) = lake.blend(c, refl, fr, va, vc, fog, fc);
                let want = lake.over(c, behind, refl, fr, va, vc, fog, fc);
                assert!((behind * k + s - want).abs() < 1e-5, "{c} {behind} {refl} {fr} {va}: {} vs {want}", behind * k + s);
            }
        }
        assert!((lake.fresnel_at(1.0) - 0.63).abs() < 1e-3);
        assert!((lake.fresnel_at(0.0) - 0.9).abs() < 1e-3);
        assert_eq!(lake.fresnel_at(-0.5), 0.9);
        // At the shore (vertex alpha 0) the water is gone: only what is behind shows.
        assert_eq!(lake.blend(0, 0.6, 0.7, 0.0, 1.0, 0.0, 0.0), (1.0, 0.0));
    }

    #[test]
    fn name_rules() {
        assert_eq!(classify("N:\\x\\A10_Wall[DSB].mtd", None).blend, Blend::Opaque);
        assert_eq!(classify("A10_grass[DSB]_Edge.mtd", None).blend, Blend::AlphaTest);
        assert_eq!(classify("A07_yuki[DSB][L]Alp.mtd", None).blend, Blend::Alpha);
        assert_eq!(classify("A16_light_shaft[Dn]_Add.mtd", None).blend, Blend::Add);
        assert_eq!(classify("A01_water[We].mtd", None).blend, Blend::Water);
        assert_eq!(classify("A01_water[We].mtd", None).water, Some(Water::default()));
        assert_eq!(classify("A10_Wall[DSB][L].mtd", None).water, None);
        let s = classify("A10_Sky[Dn].mtd", None);
        assert!(s.sky && !s.lit);
        let l = classify("A10_Wall[DSB][L].mtd", None);
        assert!(l.has_bump && l.has_specular && l.has_lightmap && l.lit);
    }

    #[test]
    fn mtd_values_override_names() {
        let m = mtd::Mtd {
            params: vec![
                ("g_BlendMode".into(), "int".into(), Some(mtd::Value::Int(vec![36]))),
                ("g_LightingType".into(), "int".into(), Some(mtd::Value::Int(vec![0]))),
                ("g_TexScroll_0".into(), "float2".into(), Some(mtd::Value::Float(vec![0.1, -0.2]))),
            ],
            ..Default::default()
        };
        let i = classify("A10_Wall[DSB].mtd", Some(&m));
        assert_eq!(i.blend, Blend::Add);
        assert!(!i.lit);
        assert_eq!(i.scroll, [0.1, -0.2]);
    }

    #[test]
    fn blend_modes() {
        assert_eq!(Blend::from_mode(1), Blend::AlphaTest);
        assert_eq!(Blend::from_mode(34), Blend::Alpha);
        assert_eq!(Blend::from_mode(9), Blend::Water);
        assert!(Blend::Add.is_blended() && !Blend::AlphaTest.is_blended());
    }
}
