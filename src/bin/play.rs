//! openDS player: SDL2 + OpenGL (GLES2 on Linux handhelds, desktop GL elsewhere).
use opends::actor::{Clips, Controls, Hero, Npc};
use opends::character::{Character, SKIN_VERT_BYTES, palette_rows, resolve_loadout_gp};
use opends::combat;
use opends::game::World;
use opends::gameparam::GameParams;
use opends::collide::{Collider, Tri};
use opends::drawparam::Env;
use opends::flver::Affine;
use opends::logln;
use opends::map::{EnemySpawn, Options, PREFETCH_DIST, Scene, VERT_BYTES};
use opends::material::{Blend, Library};
use opends::math::{Frustum, dir_from_angles, look_dir, mul, perspective};
use opends::player::{Input, Player};
use opends::save::Save;
use opends::vfs::Vfs;
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Scancode};
use sdl2::video::{GLProfile, SwapInterval};
use std::collections::HashMap;
use std::ffi::CString;
use std::sync::Arc;
use std::time::{Duration, Instant};

const VS: &str = "attribute vec3 a_pos; attribute vec2 a_uv; attribute vec2 a_uv1; attribute vec4 a_nrm; attribute vec4 a_tan; attribute vec2 a_uv2; attribute vec4 a_col;
uniform mat4 u_mvp; uniform vec3 u_eye; uniform vec3 u_offset; uniform vec2 u_scroll; uniform float u_lit;
uniform vec3 u_l0d; uniform vec3 u_l0c; uniform vec3 u_l1d; uniform vec3 u_l1c; uniform vec3 u_l2d; uniform vec3 u_l2c;
uniform vec3 u_ambU; uniform vec3 u_ambD;
uniform vec4 u_plPos[4]; uniform vec4 u_plCol[4];
// NormalToAlpha (radians): x = the angle where it has faded out, y = where it shows whole; x 0 = off.
uniform vec2 u_n2a;
// The vertex colour (MatInfo::vertex_color): x 1 = its RGB multiplies the diffuse, y 1 = its
// alpha fades the surface (blended materials that are not two-texture blends).
uniform vec2 u_vcol;
varying vec2 v_uv; varying vec2 v_uv1; varying vec3 v_light; varying float v_dist; varying vec3 v_pl; varying float v_blend; varying vec2 v_uv2; varying float v_fade; varying vec3 v_col;
varying vec3 v_envc; varying vec3 v_amb;
#ifdef HIGH
varying vec3 v_n; varying vec3 v_t; varying vec3 v_b; varying vec3 v_view;
// The shadow map's coordinate (`shadow::LightView::tex`, DS1's c137..c140).
uniform mat4 u_shMat; varying vec4 v_sh;
#endif
// DS1's HemEnv light (characters and objects without a lightmap): the env-diffuse ambient
// cube (+X -X +Y -Y +Z -Z, `Env::env_cube`) in place of the directional lights.
uniform vec3 u_envCube[6]; uniform float u_hemEnv;
vec3 env_cube(vec3 n){ vec3 q = n * n;
 return q.x * (n.x > 0.0 ? u_envCube[0] : u_envCube[1]) + q.y * (n.y > 0.0 ? u_envCube[2] : u_envCube[3]) + q.z * (n.z > 0.0 ? u_envCube[4] : u_envCube[5]); }
// Point lights (torches) as DS1's FRPG_Phn_*Pnt* shaders: full to dwindleBegin (pos.w),
// falling linearly to none at dwindleEnd (col.w), times the cosine to the light.
vec3 point_lights(vec3 p, vec3 n){
 vec3 s = vec3(0.0);
 for (int i = 0; i < 4; i++) {
  vec3 d = u_plPos[i].xyz - p; float l = length(d);
  float a = clamp((u_plCol[i].w - l) / max(u_plCol[i].w - u_plPos[i].w, 0.01), 0.0, 1.0);
  s += u_plCol[i].rgb * a * max(dot(n, d / max(l, 0.001)), 0.0);
 }
 return s;
}
void main(){
 vec3 p = a_pos + u_offset;
 gl_Position = u_mvp * vec4(p, 1.0);
 v_uv = a_uv + u_scroll; v_uv1 = a_uv1; v_blend = a_nrm.w; v_uv2 = a_uv2;
 vec3 n = normalize(a_nrm.xyz + vec3(0.0, 0.0001, 0.0));
 vec3 amb = mix(u_ambD, u_ambU, n.y * 0.5 + 0.5);
 vec3 dl = u_hemEnv > 0.5 ? env_cube(n) : u_l0c * max(dot(n, u_l0d), 0.0) + u_l1c * max(dot(n, u_l1d), 0.0) + u_l2c * max(dot(n, u_l2d), 0.0);
 v_light = mix(vec3(1.0), amb + dl, u_lit);
 v_envc = env_cube(n); v_amb = amb;
 v_pl = point_lights(p, n) * u_lit;
 v_dist = length(p - u_eye);
 v_col = mix(vec3(1.0), a_col.rgb, u_vcol.x);
 v_fade = mix(1.0, a_col.a, u_vcol.y);
 if (u_n2a.x > 0.0) {
  float ang = acos(clamp(abs(dot(n, (u_eye - p) / max(v_dist, 0.001))), 0.0, 1.0));
  v_fade *= clamp((u_n2a.x - ang) / max(u_n2a.x - u_n2a.y, 0.001), 0.0, 1.0);
 }
#ifdef HIGH
 v_n = n; v_t = normalize(a_tan.xyz + vec3(0.0001, 0.0, 0.0)); v_b = cross(n, v_t) * (a_tan.w < 0.0 ? -1.0 : 1.0); v_view = u_eye - p;
 v_sh = u_shMat * vec4(p, 1.0);
#endif
}";

const FS: &str = "#ifdef GL_ES
precision mediump float;
#endif
uniform sampler2D u_tex; uniform sampler2D u_lm; uniform sampler2D u_nm; uniform sampler2D u_sm; uniform sampler2D u_tex2;
uniform float u_useD2;
uniform float u_alphaRef; uniform float u_useLm; uniform float u_alpha; uniform float u_lmScale;
// A dying NPC dissolving (0..1): its body pales to ash white as it fades (until FFX wisps).
uniform float u_ash;
uniform vec4 u_fog; uniform vec3 u_fogCol; uniform float u_lit; uniform vec3 u_tint;
uniform float u_fogWall; uniform float u_time;
uniform vec3 u_toneC; uniform vec4 u_toneB;
// LightBank's envDif colour ([`Env::env_dif`]): DS1 tints the lightmap with it.
uniform vec3 u_envDif;
// DS1's eye adaptation (ToneMapBank): the exposure its map shaders scale the scene by (c135).
uniform float u_exposure;
// 1: the lightmap as before DS1's formula (`OPENDS_OLD_LIGHT`), 0.35 of the lights + lightmap.
uniform float u_oldLight;
// 1: the shadow pass, writing the depth as DS1's shadow map stores it (`shadow::pack`).
uniform float u_depthOut;
// DS1's HemEnv terms at the normal: the env-diffuse cube and the hemisphere.
varying vec3 v_envc; varying vec3 v_amb;
// DS1's water (`material::Water`, FRPG_Water_Reflect): u_water 1 on water. u_wCol: WaterColor,
// u_wFres: Fresnel pow, bias, scale, u_wMisc: wave height, specular power, fade begin; the
// height texture's three layers: scales u_wTile, weights u_wBlend, scroll offsets u_wOff01/2.
uniform float u_water; uniform vec4 u_wCol; uniform vec3 u_wFres; uniform vec3 u_wFresCol; uniform vec3 u_wMisc;
uniform vec3 u_wTile; uniform vec3 u_wBlend; uniform vec4 u_wOff01; uniform vec2 u_wOff2;
// [?] How bright the shores and trees the water mirrors are, for the light on them.
#define WATER_SURROUND 0.25
varying vec2 v_uv; varying vec2 v_uv1; varying vec3 v_light; varying float v_dist; varying vec3 v_pl; varying float v_blend; varying vec2 v_uv2; varying float v_fade; varying vec3 v_col;
#ifdef HIGH
uniform float u_useNm; uniform float u_useSm;
uniform vec3 u_l0d; uniform vec3 u_l0c; uniform vec3 u_l1d; uniform vec3 u_l1c; uniform vec3 u_l2d; uniform vec3 u_l2c;
uniform vec3 u_ambU; uniform vec3 u_ambD; uniform vec3 u_sd; uniform vec3 u_sc;
varying vec3 v_n; varying vec3 v_t; varying vec3 v_b; varying vec3 v_view;
// DS1's HemEnv light (characters and objects without a lightmap): the env-diffuse ambient
// cube (+X -X +Y -Y +Z -Z, `Env::env_cube`) in place of the directional lights.
uniform vec3 u_envCube[6]; uniform float u_hemEnv;
vec3 env_cube(vec3 n){ vec3 q = n * n;
 return q.x * (n.x > 0.0 ? u_envCube[0] : u_envCube[1]) + q.y * (n.y > 0.0 ? u_envCube[2] : u_envCube[3]) + q.z * (n.z > 0.0 ? u_envCube[4] : u_envCube[5]); }
// The point lights per pixel, as DS1's (per vertex, a pool smaller than a wall's quad is lost).
uniform vec4 u_plPos[4]; uniform vec4 u_plCol[4]; uniform vec3 u_eye;
vec3 point_lights(vec3 p, vec3 n){
 vec3 s = vec3(0.0);
 for (int i = 0; i < 4; i++) {
  vec3 d = u_plPos[i].xyz - p; float l = length(d);
  float a = clamp((u_plCol[i].w - l) / max(u_plCol[i].w - u_plPos[i].w, 0.01), 0.0, 1.0);
  s += u_plCol[i].rgb * a * max(dot(n, d / max(l, 0.001)), 0.0);
 }
 return s;
}
// The water's height: DS1's height map pass (FRPG_Water_HeightMap), three scrolling layers of
// the height texture's red channel.
float water_height(vec2 uv){
 return u_wBlend.x * texture2D(u_nm, uv * u_wTile.x + u_wOff01.xy).r + u_wBlend.y * texture2D(u_nm, uv * u_wTile.y + u_wOff01.zw).r
  + u_wBlend.z * texture2D(u_nm, uv * u_wTile.z + u_wOff2).r;
}
// [?] How far a unit of height slope (per uv0, x the wave height) tilts the water's normal.
#define WATER_SLOPE 0.05
// DS1's shadows (`shadow.rs`, its `FRPG_*Sdw` shaders): u_shOn 1 on a receiver; u_shK the
// light kept in full shadow is 1 - u_shK; u_shFade: fade end, 1 / fade length, depth bias.
uniform sampler2D u_shTex; uniform float u_shOn; uniform vec3 u_shK; uniform vec3 u_shFade;
varying vec4 v_sh;
#define SH_SIZE 2048.0
// The 4x4 grid of depth tests at +-0.5 and +-1.5 texels, as DS1's; 0 off the map.
float shadow_taps(){
 vec3 s = v_sh.xyz / v_sh.w;
 if (s.x <= 0.0 || s.y <= 0.0 || s.x >= 1.0 || s.y >= 1.0 || s.z >= 1.0) return 0.0;
 float z = s.z - u_shFade.z; float n = 0.0;
 for (int i = 0; i < 4; i++) {
  for (int j = 0; j < 4; j++) {
   vec2 o = (vec2(float(i), float(j)) - 1.5) / SH_SIZE;
   float d = dot(texture2D(u_shTex, s.xy + o).rgb, vec3(255.0 / 256.0, 255.0 / 65536.0, 255.0 / 16777216.0));
   n += d < z ? 1.0 : 0.0;
  }
 }
 return n / 16.0;
}
// What the water mirrors: DS1 draws the scene mirrored in the water's plane (FRPG_Water_Reflect's
// s0), read at the fragment's own spot on screen moved by the wave normal's x and z times the
// MTD's ReflectBand (c124). u_reflOn 1 where that picture is drawn (normal mode, the nearest
// water's plane); u_reflInfo: 1 / the screen's width and height, ReflectBand.
// Without it: the horizon's fog edge-on, higher up the shores and trees around it, as the
// area's light from that side (the env cube) on a surface WATER_SURROUND bright.
uniform sampler2D u_reflTex; uniform float u_reflOn; uniform vec3 u_reflInfo;
// DS1's light scattering after the fog (`drawparam::Scatter::consts`, c104-c111): u_scOn 1 on a
// part whose row hazes; extinction per metre, Rayleigh's and Mie's shares, Henyey-Greenstein's
// terms, the light scattered in, the reflectance, the blend, towards the sun.
uniform float u_scOn; uniform vec3 u_scBeta; uniform vec3 u_scRay; uniform vec3 u_scMie; uniform vec3 u_scHG;
uniform vec3 u_scLight; uniform vec3 u_scRefl; uniform float u_scBlend; uniform vec3 u_scSun;
// `ray`: from the eye to the point.
vec3 scatter(vec3 col, vec3 ray){
 float d = length(ray); float c = dot(ray / max(d, 0.0001), u_scSun);
 vec3 F = exp2(-u_scBeta * d);
 float ph = u_scHG.x * pow(max(u_scHG.y - u_scHG.z * c, 0.0001), -1.5);
 vec3 ins = (u_scRay * (1.0 + c * c) + u_scMie * ph) * (1.0 - F) * u_scLight;
 return mix(col, col * F * u_scRefl + ins, u_scBlend);
}
// The mirrored pass: (1, the plane's height) drops what is under the water.
uniform vec2 u_clip;
vec3 water_reflection(vec3 r, vec3 n){
 if (u_reflOn > 0.5) return texture2D(u_reflTex, gl_FragCoord.xy * u_reflInfo.xy + n.xz * u_reflInfo.z).rgb / max(u_exposure, 0.001);
 return mix(u_fogCol, env_cube(r) * WATER_SURROUND, smoothstep(0.0, 0.3, r.y));
}
#endif
// Value noise for the fog gates (a mediump-safe hash: small inputs, no sin).
float hash2(vec2 p){ p = fract(p * 0.3183099 + 0.1); p *= 17.0; return fract(p.x * p.y * (p.x + p.y)); }
float vnoise(vec2 p){ vec2 i = floor(p); vec2 f = fract(p); f = f * f * (3.0 - 2.0 * f);
 return mix(mix(hash2(i), hash2(i + vec2(1.0, 0.0)), f.x), mix(hash2(i + vec2(0.0, 1.0)), hash2(i + vec2(1.0, 1.0)), f.x), f.y); }
float fbm(vec2 p){ return 0.5 * vnoise(p) + 0.3 * vnoise(p * 2.03 + vec2(1.7, 9.2)) + 0.2 * vnoise(p * 4.01 + vec2(8.3, 2.8)); }
#define FOG_LO 0.55
#define FOG_SPAN 0.38
void main(){
#ifdef HIGH
 if (u_clip.x > 0.5 && (u_eye - v_view).y < u_clip.y) discard;
#endif
 if (u_depthOut > 0.5) {
  if (texture2D(u_tex, v_uv).a * v_fade < u_alphaRef) discard;
  vec3 e = fract(gl_FragCoord.z * vec3(1.0, 256.0, 65536.0));
  e.xy -= e.yz / 256.0;
  gl_FragColor = vec4(e * (256.0 / 255.0), 1.0);
  return;
 }
 if (u_fogWall > 0.5) {
  // Fog gate as DS1's (a recording of the original: the Asylum balcony fog): neutral grey
  // cloudy wisps, stretched upright and drifting up, 0.55-0.85 bright (median 0.64); nothing
  // shows through (not transparent at all); the sides and top dim a little,
  // as the recording's do near the walls. v_uv: metres on the gate, v_uv1: -1..1.
  vec2 q = vec2(v_uv.x * 1.3, v_uv.y * 0.8);
  // A slow warp curls the wisps into clouds.
  q += 0.45 * vec2(vnoise(q * 0.7 + vec2(0.0, 0.06 * u_time)), vnoise(q * 0.7 + vec2(5.2, 1.3 - 0.05 * u_time)));
  float a = fbm(q + vec2(0.05 * u_time, -0.16 * u_time));
  float b = fbm(q * 1.3 + vec2(3.1 - 0.07 * u_time, 1.7 - 0.10 * u_time));
  // Darker grey base, brighter wisps: the noise (about 0.40-0.65) squared onto the range.
  float n = clamp((0.6 * a + 0.4 * b - 0.40) * 4.0, 0.0, 1.0);
  float v = FOG_LO + FOG_SPAN * n * n;
  float edge = (1.0 - smoothstep(0.80, 1.0, abs(v_uv1.x))) * (1.0 - smoothstep(0.82, 1.0, v_uv1.y));
  gl_FragColor = vec4(vec3(mix(FOG_LO * 0.8, v, edge)), 1.0);
  return;
 }
 if (u_water > 0.5) {
  // DS1's water: lerp(R', fog(lerp(R', reflection, fresnel) x vertex colour), shore fade), where
  // R' = lerp(the scene under it, WaterColor, its alpha x the vertex alpha). The scene under
  // it is what is drawn behind (no refraction ripple): blended as behind x k + s, as
  // `material::Water::blend` (tested against the lerps); the fresnel as `Water::fresnel_at`.
  float va = v_fade; float vc = dot(v_col, vec3(1.0 / 3.0));
#ifdef HIGH
  float e = 1.0 / (128.0 * max(u_wTile.x, max(u_wTile.y, u_wTile.z)));
  float h0 = water_height(v_uv);
  vec2 g = vec2(water_height(v_uv + vec2(e, 0.0)) - h0, water_height(v_uv + vec2(0.0, e)) - h0) / e * u_wMisc.x * WATER_SLOPE;
  vec3 wn = normalize(normalize(v_n) - v_t * g.x - v_b * g.y);
  vec3 vv = normalize(v_view);
  float ndv = dot(wn, vv);
  vec3 r = reflect(-vv, wn);
  vec3 rc = water_reflection(r, wn) * u_wFresCol + u_sc * pow(max(dot(r, u_sd), 0.0001), u_wMisc.y);
#else
  // LOW: no waves; what is overhead (the env cube at the vertex), seen half edge-on.
  float ndv = 0.5; vec3 rc = v_envc * WATER_SURROUND * u_wFresCol;
#endif
  float p = ndv > 0.0 ? pow(max(1.0 - ndv, 0.0001), u_wFres.x) : 1.0;
  float fr = clamp((u_wFres.y + (1.0 - u_wFres.y) * p) * u_wFres.z, 0.0, 1.0);
  float a = clamp(u_wCol.a * va, 0.0, 1.0);
  float ed = clamp(min(u_wMisc.z, va) / max(u_wMisc.z, 0.001), 0.0, 1.0);
  float fo = u_fog.w * u_fog.z * clamp((v_dist - u_fog.x) / max(u_fog.y - u_fog.x, 1.0), 0.0, 1.0);
  float kr = (1.0 - ed) + ed * (1.0 - fo) * vc * (1.0 - fr);
  // WaterColor, the fog and the sun are all in DS1's working space (the scene / c135.x/c135.y),
  // so all come out x the exposure, as the scene under the water.
  vec3 s = kr * a * u_wCol.rgb + ed * (1.0 - fo) * vc * fr * rc + ed * fo * u_fogCol;
  float al = clamp(1.0 - kr * (1.0 - a), 0.001, 1.0);
  vec3 wl = s / al;
#ifdef HIGH
  if (u_scOn > 0.5) wl = scatter(wl, -v_view);
#endif
  vec3 wc = clamp((wl * u_exposure - 0.5) * u_toneC + 0.5, 0.0, 1.0) * u_toneB.rgb;
  gl_FragColor = vec4(mix(vec3(dot(wc, vec3(0.299, 0.587, 0.114))), wc, u_toneB.w), al);
  return;
 }
 vec4 c = texture2D(u_tex, v_uv);
 // Two-texture map blends ([ML] MTDs): g_Diffuse is the base, the vertex alpha paints in
 // g_Diffuse_2 (most blend meshes are mostly alpha 0; the Asylum's stair ramps, stone in
 // DS1's frames, turn to brick the other way round).
 if (u_useD2 > 0.5) c.rgb = mix(c.rgb, texture2D(u_tex2, v_uv2).rgb, v_blend);
 c.a *= v_fade;
 if (c.a < u_alphaRef) discard;
 c.rgb *= u_tint * v_col;
 vec3 light = v_light;
 vec3 envc = v_envc; vec3 hamb = v_amb;
 vec3 spec = vec3(0.0);
 // The light a shadow leaves: lightmaps are capped by it, the env cube's light scaled.
 vec3 shk = vec3(1.0);
#ifdef HIGH
 if (u_shOn > 0.5) shk = 1.0 - shadow_taps() * clamp((u_shFade.x - length(v_view)) * u_shFade.y, 0.0, 1.0) * u_shK;
 vec3 n = normalize(v_n);
 if (u_useNm > 0.5) {
  vec3 t = texture2D(u_nm, v_uv).xyz * 2.0 - 1.0;
  n = normalize(v_t * t.x + v_b * t.y + n * max(t.z, 0.2));
 }
 vec3 amb = mix(u_ambD, u_ambU, n.y * 0.5 + 0.5);
 vec3 dl = u_hemEnv > 0.5 ? env_cube(n) : u_l0c * max(dot(n, u_l0d), 0.0) + u_l1c * max(dot(n, u_l1d), 0.0) + u_l2c * max(dot(n, u_l2d), 0.0);
 light = mix(vec3(1.0), amb + dl * shk, u_lit);
 envc = env_cube(n); hamb = amb;
 if (u_useSm > 0.5) {
  vec3 h = normalize(u_sd + normalize(v_view));
  spec = texture2D(u_sm, v_uv).rgb * u_sc * pow(max(dot(n, h), 0.0), 24.0) * u_lit;
 }
#endif
 // DS1's FRPG_Phn_*Lit*_HemEnv: lightmap x env cube (x envDif colour x colA/100) + hemisphere.
 if (u_useLm > 0.5) light = u_oldLight > 0.5 ? light * 0.35 + texture2D(u_lm, v_uv1).rgb * u_lmScale * u_envDif : min(texture2D(u_lm, v_uv1).rgb, shk) * envc + hamb;
#ifdef HIGH
 light += point_lights(u_eye - v_view, n) * u_lit;
#else
 light += v_pl;
#endif
 vec3 col = c.rgb * light + spec;
 float f = u_fog.w * u_fog.z * clamp((v_dist - u_fog.x) / max(u_fog.y - u_fog.x, 1.0), 0.0, 1.0);
 col = mix(col, u_fogCol, f);
#ifdef HIGH
 if (u_scOn > 0.5) col = scatter(col, -v_view);
#endif
 col *= u_exposure;
 // DrawParam ToneCorrect: contrast about mid grey, brightness, saturation.
 col = clamp((col - 0.5) * u_toneC + 0.5, 0.0, 1.0) * u_toneB.rgb;
 col = mix(vec3(dot(col, vec3(0.299, 0.587, 0.114))), col, u_toneB.w);
 col = mix(col, vec3(0.92, 0.9, 0.86), u_ash);
 gl_FragColor = vec4(col, c.a * u_alpha);
}";

#[derive(Clone)]
struct Args {
    game: String,
    map: String,
    /// Largest map texture side (`--tex`); 0 until parsed: by mode (see [`TEX_STANDARD`]).
    tex: usize,
    far: f32,
    size: (u32, u32),
    screenshot: Option<String>,
    cam: Option<[f32; 5]>,
    bench: usize,
    low: bool,
    fps: u32,
    objects: bool,
    cull: bool,
    /// Draw every map piece, ignoring DS1's draw groups (`--all-groups`, for comparison).
    all_groups: bool,
    cache: Option<String>,
    lod: [f32; 2],
    lm_scale: f32,
    /// Starting class (CharaInitParam row 3000..3009); 0 disables the third-person hero.
    class: i32,
    /// New game's gift (CharaInitParam row 2400..2408; `--gift 0..8`).
    gift: i32,
    /// New game's character name (the Create page's Name).
    name: String,
    /// Save slot (0-based; `--slot 1..4`).
    slot: usize,
    first_person: bool,
    max_enemies: usize,
    /// Largest character texture side (`--chr-tex`); 0 until parsed: by mode.
    chr_tex: usize,
    anim_dist: f32,
    /// Screenshot: simulate this many seconds with `shot_input` before capturing.
    shot_time: f32,
    shot_input: String,
    /// Debug: first-person camera framing the Nth placed enemy.
    focus: Option<usize>,
    /// Run the map's EMEVD event scripts (doors, bonfires, fog gates, boss bars).
    events: bool,
    /// Debug: pose the hero with clip `aGG_IIII` at a time before the screenshot (`name:secs`).
    shot_clip: Option<String>,
    /// Seamless world: load the neighbouring map on a worker thread while the hero walks
    /// towards its border. Off on the device (a second map in RAM; 1 GB).
    prefetch: bool,
    /// Save file (`--save`, a single slot); by default the slots in `save::default_dir()` in
    /// play (`--slot 1..4` picks one without the title), none in screenshot
    /// and bench runs.
    save: Option<String>,
    no_save: bool,
    /// Start over even if a save exists (the old one is kept as `.bak`).
    new_game: bool,
    /// Show the title screen first. Off when the command line already says what to play
    /// (`--map`, `--class`, `--new-game`, `--no-title`) and in screenshot/bench runs.
    title: bool,
    /// Screenshot of the title after these keys (`up,down,ok,back`).
    title_keys: Option<String>,
    /// `--movie name[@secs]`: plays that movie (title, opening, ending or a file name) from
    /// `secs` and ends; with `--screenshot`, the frame and subtitle at `secs`.
    movie: Option<(String, f32)>,
    /// `--no-movies`: the title, opening and credits movies are left out.
    movies: bool,
    /// Sound output (`--no-audio`; off in screenshot and bench runs).
    audio: bool,
    /// Draw text with the built-in 5x7 bitmap font instead of the game's own fonts
    /// (`--bitmap-font`: the low-res look).
    bitmap_font: bool,
    /// `--fullscreen`: start fullscreen (F11 / Alt+Enter switch at run time).
    fullscreen: bool,
    /// `--god`: god mode from the start (F1 switches it).
    god: bool,
    /// `--giveall`: every item in the inventory (F4 gives them at run time).
    giveall: bool,
    /// `--at <place>`: a testing start (named place or `<map>:x:y:z[:yaw]`), never saved.
    at: Option<String>,
    /// `--slot` was given (with `--at`: play that slot's character, read-only).
    slot_given: bool,
}

/// Texture caps (largest side, px). Standard mode shows the game's own textures (DS1's are at
/// most 1024-2048: a cap of 1024 already renders the same); low mode (`--low`, and the
/// handheld) boxes them down to 256 and stores them in 16 bits.
const TEX_STANDARD: usize = 2048;
const TEX_LOW: usize = 256;

fn parse_args() -> Args {
    let mut it = std::env::args().skip(1).peekable();
    let device = cfg!(target_os = "linux") && cfg!(target_arch = "aarch64");
    let mut a = Args {
        game: std::env::var("OPENDS_GAME_DIR").unwrap_or_else(|_| ".".into()),
        map: "m10_01_00_00".into(),
        tex: 0,
        far: 220.0,
        size: (640, 480),
        screenshot: None,
        cam: None,
        bench: 0,
        low: device,
        fps: if device { 30 } else { 0 },
        objects: true,
        cull: true,
        all_groups: false,
        cache: std::env::var("OPENDS_CACHE").ok(),
        lod: [60.0, 120.0],
        lm_scale: 1.3,
        class: 3000,
        gift: opends::title::FIRST_GIFT,
        name: String::new(),
        slot: 0,
        first_person: false,
        bitmap_font: false,
        fullscreen: false,
        god: false,
        giveall: false,
        at: None,
        slot_given: false,
        max_enemies: if device { 24 } else { 200 },
        chr_tex: 0,
        anim_dist: if device { 30.0 } else { 80.0 },
        shot_time: 1.0,
        shot_input: String::new(),
        focus: None,
        events: true,
        shot_clip: None,
        prefetch: !device,
        save: None,
        no_save: false,
        new_game: false,
        title: true,
        title_keys: None,
        movie: None,
        movies: true,
        audio: true,
    };
    if let Some(f) = it.peek() {
        if !f.starts_with("--") {
            a.game = it.next().unwrap();
        }
    }
    while let Some(k) = it.next() {
        let mut v = || it.next().unwrap_or_default();
        match k.as_str() {
            "--map" => {
                a.map = v();
                a.title = false;
            }
            "--tex" => a.tex = v().parse().unwrap_or(TEX_LOW),
            "--far" => a.far = v().parse().unwrap_or(220.0),
            "--size" => {
                let w = v().parse().unwrap_or(640);
                a.size = (w, v().parse().unwrap_or(480));
            }
            "--screenshot" => a.screenshot = Some(v()),
            "--bench" => a.bench = v().parse().unwrap_or(0),
            "--low" => a.low = true,
            "--high" => a.low = false,
            "--fps" => a.fps = v().parse().unwrap_or(0),
            "--no-objects" => a.objects = false,
            "--no-cull" => a.cull = false,
            "--all-groups" => a.all_groups = true,
            "--cache" => a.cache = Some(v()),
            "--lod" => {
                let l1 = v().parse().unwrap_or(60.0);
                a.lod = [l1, v().parse().unwrap_or(120.0)];
            }
            // The old lightmap formula's scale (`OPENDS_OLD_LIGHT`); DS1's own has none.
            "--lightmap-scale" => a.lm_scale = v().parse().unwrap_or(1.3),
            "--class" => {
                let c: i32 = v().parse().unwrap_or(0);
                a.class = if c < 100 { 3000 + c } else { c };
                a.title = false;
            }
            "--slot" => {
                a.slot = v().parse::<usize>().unwrap_or(1).clamp(1, opends::save::SLOTS) - 1;
                a.slot_given = true;
            }
            "--gift" => {
                let g: i32 = v().parse().unwrap_or(0);
                a.gift = if g < 100 { opends::title::FIRST_GIFT + g } else { g };
            }
            "--first-person" => a.first_person = true,
            "--bitmap-font" => a.bitmap_font = true,
            "--fullscreen" => a.fullscreen = true,
            "--god" => a.god = true,
            "--giveall" => a.giveall = true,
            "--at" => {
                let at = v();
                if at == "list" || (opends::places::find(&at).is_none() && opends::places::parse_coords(&at).is_none()) {
                    if at != "list" {
                        eprintln!("Unknown place '{at}'. Places:");
                    }
                    for p in opends::places::PLACES {
                        println!("  {:<22} {} ({})", p.name, p.what, p.map);
                    }
                    println!("  <map>:x:y:z[:yaw]      any position, e.g. m10_01_00_00:-6:17:-110:120");
                    std::process::exit(if at == "list" { 0 } else { 1 });
                }
                a.at = Some(at);
                a.title = false;
            }
            "--enemies" => a.max_enemies = v().parse().unwrap_or(0),
            "--no-enemies" => a.max_enemies = 0,
            "--chr-tex" => a.chr_tex = v().parse().unwrap_or(128),
            "--anim-dist" => a.anim_dist = v().parse().unwrap_or(30.0),
            "--shot-time" => a.shot_time = v().parse().unwrap_or(1.0),
            "--shot-input" => a.shot_input = v(),
            "--focus" => a.focus = v().parse().ok(),
            "--no-events" => a.events = false,
            "--no-prefetch" => a.prefetch = false,
            "--prefetch" => a.prefetch = true,
            "--save" => a.save = Some(v()),
            "--no-save" => a.no_save = true,
            "--new-game" => {
                a.new_game = true;
                a.title = false;
            }
            "--no-title" => a.title = false,
            "--no-audio" => a.audio = false,
            "--title-keys" => a.title_keys = Some(v()),
            "--movie" => {
                let s = v();
                let (n, t) = s.split_once('@').unwrap_or((&s, "0"));
                let n = match n {
                    "title" => opends::movie::TITLE,
                    "opening" => opends::movie::OPENING,
                    "ending" | "credits" => opends::movie::ENDING,
                    other => other,
                };
                a.movie = Some((n.to_string(), t.parse().unwrap_or(0.0)));
            }
            "--no-movies" => a.movies = false,
            "--shot-clip" => a.shot_clip = Some(v()),
            "--cam" => {
                let mut c = [0.0f32; 5];
                for x in c.iter_mut() {
                    *x = v().parse().unwrap_or(0.0);
                }
                a.cam = Some(c);
            }
            other => eprintln!("unknown option {other}"),
        }
    }
    if a.tex == 0 {
        a.tex = if a.low { TEX_LOW } else { TEX_STANDARD };
    }
    if a.chr_tex == 0 {
        a.chr_tex = if device { 128 } else if a.low { TEX_LOW } else { TEX_STANDARD };
    }
    if (a.screenshot.is_some() && a.title_keys.is_none()) || a.bench > 0 {
        a.title = false;
    }
    // Screenshot and bench runs skip the movies (`--movie` still plays the one asked for).
    if a.screenshot.is_some() || a.bench > 0 || a.title_keys.is_some() {
        a.movies = false;
    }
    // A bench is silent unless OPENDS_BENCH_AUDIO is set (checking music and ambience live).
    if a.screenshot.is_some() || (a.bench > 0 && std::env::var_os("OPENDS_BENCH_AUDIO").is_none()) {
        a.audio = false;
    }
    a
}

unsafe fn compile(kind: u32, src: &str) -> u32 {
    unsafe {
        let s = gl::CreateShader(kind);
        let c = CString::new(src).unwrap();
        gl::ShaderSource(s, 1, &c.as_ptr(), std::ptr::null());
        gl::CompileShader(s);
        let mut ok = 0;
        gl::GetShaderiv(s, gl::COMPILE_STATUS, &mut ok);
        if ok == 0 {
            let mut buf = vec![0u8; 4096];
            let mut n = 0;
            gl::GetShaderInfoLog(s, 4096, &mut n, buf.as_mut_ptr() as *mut _);
            panic!("shader error: {}", String::from_utf8_lossy(&buf[..n as usize]));
        }
        s
    }
}

const UNIFORMS: [&str; 72] = [
    "u_mvp", "u_eye", "u_offset", "u_scroll", "u_lit", "u_l0d", "u_l0c", "u_l1d", "u_l1c", "u_l2d", "u_l2c", "u_ambU", "u_ambD", "u_tex",
    "u_lm", "u_nm", "u_sm", "u_alphaRef", "u_useLm", "u_alpha", "u_fog", "u_fogCol", "u_useNm", "u_useSm", "u_sd", "u_sc", "u_lmScale",
        "u_tint", "u_fogWall", "u_time", "u_plPos", "u_plCol", "u_toneC", "u_toneB", "u_ash", "u_tex2", "u_useD2", "u_n2a", "u_vcol",
    "u_envDif", "u_envCube", "u_hemEnv", "u_exposure", "u_oldLight", "u_water", "u_wCol", "u_wFres", "u_wFresCol", "u_wMisc", "u_wTile",
    "u_wBlend", "u_wOff01", "u_wOff2", "u_depthOut", "u_shMat", "u_shTex", "u_shOn", "u_shK", "u_shFade", "u_reflTex", "u_reflOn",
    "u_reflInfo", "u_clip", "u_scOn", "u_scBeta", "u_scRay", "u_scMie", "u_scHG", "u_scLight", "u_scRefl", "u_scBlend", "u_scSun",
];

/// GPU skinning: up to MAX_PALETTE bones as 3 rows each, already multiplied by the
/// instance transform, so positions come out in world space.
const SKIN_VS: &str = "attribute vec3 a_pos; attribute vec2 a_uv; attribute vec4 a_nrm; attribute vec4 a_bi; attribute vec4 a_bw;
uniform mat4 u_mvp; uniform vec3 u_eye; uniform float u_lit;
uniform vec3 u_l0d; uniform vec3 u_l0c; uniform vec3 u_l1d; uniform vec3 u_l1c; uniform vec3 u_l2d; uniform vec3 u_l2c;
uniform vec3 u_ambU; uniform vec3 u_ambD;
uniform vec4 u_bones[108];
uniform vec4 u_plPos[4]; uniform vec4 u_plCol[4];
// DS1's HemEnv light (characters and objects without a lightmap): the env-diffuse ambient
// cube (+X -X +Y -Y +Z -Z, `Env::env_cube`) in place of the directional lights.
uniform vec3 u_envCube[6]; uniform float u_hemEnv;
vec3 env_cube(vec3 n){ vec3 q = n * n;
 return q.x * (n.x > 0.0 ? u_envCube[0] : u_envCube[1]) + q.y * (n.y > 0.0 ? u_envCube[2] : u_envCube[3]) + q.z * (n.z > 0.0 ? u_envCube[4] : u_envCube[5]); }
varying vec2 v_uv; varying vec2 v_uv1; varying vec3 v_light; varying float v_dist; varying vec3 v_pl; varying float v_blend; varying vec2 v_uv2; varying float v_fade; varying vec3 v_col;
varying vec3 v_envc; varying vec3 v_amb;
vec3 xf(float b, vec4 v){ int i = int(b) * 3; return vec3(dot(u_bones[i], v), dot(u_bones[i + 1], v), dot(u_bones[i + 2], v)); }
vec3 point_lights(vec3 p, vec3 n){
 vec3 s = vec3(0.0);
 for (int i = 0; i < 4; i++) {
  vec3 d = u_plPos[i].xyz - p; float l = length(d);
  float a = clamp((u_plCol[i].w - l) / max(u_plCol[i].w - u_plPos[i].w, 0.01), 0.0, 1.0);
  s += u_plCol[i].rgb * a * max(dot(n, d / max(l, 0.001)), 0.0);
 }
 return s;
}
void main(){
 vec4 p0 = vec4(a_pos, 1.0); vec4 n0 = vec4(a_nrm.xyz, 0.0);
 vec3 p = xf(a_bi.x, p0) * a_bw.x + xf(a_bi.y, p0) * a_bw.y + xf(a_bi.z, p0) * a_bw.z + xf(a_bi.w, p0) * a_bw.w;
 vec3 n = xf(a_bi.x, n0) * a_bw.x + xf(a_bi.y, n0) * a_bw.y + xf(a_bi.z, n0) * a_bw.z + xf(a_bi.w, n0) * a_bw.w;
 gl_Position = u_mvp * vec4(p, 1.0);
 v_uv = a_uv; v_uv1 = a_uv; v_blend = 0.0; v_uv2 = a_uv; v_fade = 1.0; v_col = vec3(1.0);
 n = normalize(n + vec3(0.0, 0.0001, 0.0));
 vec3 amb = mix(u_ambD, u_ambU, n.y * 0.5 + 0.5);
 vec3 dl = u_hemEnv > 0.5 ? env_cube(n) : u_l0c * max(dot(n, u_l0d), 0.0) + u_l1c * max(dot(n, u_l1d), 0.0) + u_l2c * max(dot(n, u_l2d), 0.0);
 v_light = mix(vec3(1.0), amb + dl, u_lit);
 v_envc = vec3(0.0); v_amb = amb;
 v_pl = point_lights(p, n) * u_lit;
 v_dist = length(p - u_eye);
}";

const SKIN_UNIFORMS: [&str; 40] = [
    "u_mvp", "u_eye", "", "", "u_lit", "u_l0d", "u_l0c", "u_l1d", "u_l1c", "u_l2d", "u_l2c", "u_ambU", "u_ambD", "u_tex", "u_lm", "",
    "", "u_alphaRef", "u_useLm", "u_alpha", "u_fog", "u_fogCol", "", "", "", "", "u_lmScale", "u_bones", "u_tint", "", "u_plPos", "u_plCol",
    "u_toneC", "u_toneB", "u_ash", "u_envDif", "u_envCube", "u_hemEnv", "u_exposure", "u_depthOut",
];

struct Prog {
    id: u32,
    names: &'static [&'static str],
    loc: Vec<i32>,
}

impl Prog {
    unsafe fn new(high: bool) -> Prog {
        let def = if high { "#define HIGH\n" } else { "" };
        // `#ifdef GL_ES` must stay first in the fragment shader on some drivers, so the define is prepended to both.
        unsafe { Prog::build(&format!("{def}{VS}"), &format!("{def}{FS}"), &["a_pos", "a_uv", "a_uv1", "a_nrm", "a_tan", "a_uv2", "a_col"], &UNIFORMS) }
    }

    unsafe fn skinned() -> Prog {
        unsafe { Prog::build(SKIN_VS, FS, &["a_pos", "a_uv", "a_nrm", "a_bi", "a_bw"], &SKIN_UNIFORMS) }
    }

    unsafe fn build(vs: &str, fs: &str, attribs: &[&str], names: &'static [&'static str]) -> Prog {
        unsafe {
            let p = gl::CreateProgram();
            gl::AttachShader(p, compile(gl::VERTEX_SHADER, vs));
            gl::AttachShader(p, compile(gl::FRAGMENT_SHADER, fs));
            for (i, n) in attribs.iter().enumerate() {
                let c = CString::new(*n).unwrap();
                gl::BindAttribLocation(p, i as u32, c.as_ptr());
            }
            gl::LinkProgram(p);
            let mut ok = 0;
            gl::GetProgramiv(p, gl::LINK_STATUS, &mut ok);
            if ok == 0 {
                let mut buf = vec![0u8; 4096];
                let mut n = 0;
                gl::GetProgramInfoLog(p, 4096, &mut n, buf.as_mut_ptr() as *mut _);
                panic!("shader link failed: {}", String::from_utf8_lossy(&buf[..n as usize]));
            }
            let loc = names
                .iter()
                .map(|u| if u.is_empty() { -1 } else { gl::GetUniformLocation(p, CString::new(*u).unwrap().as_ptr()) })
                .collect();
            let prog = Prog { id: p, names, loc };
            // A scale of 1 until the eye adaptation sets it (GL starts uniforms at 0: black).
            gl::UseProgram(p);
            gl::Uniform1f(prog.u("u_exposure"), 1.0);
            prog
        }
    }
    fn u(&self, name: &str) -> i32 {
        self.names.iter().position(|u| *u == name).map_or(-1, |i| self.loc[i])
    }
}

/// A summon sign until the FFX effects exist (DS1's is an effect: a sigil of light on the
/// ground, golden for the Warriors of Sunlight): a soft ring with a glowing core, white, tinted
/// when drawn.
fn sign_glow_image() -> opends::dds::Image {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let (u, v) = ((x as f32 + 0.5) / N as f32 * 2.0 - 1.0, (y as f32 + 0.5) / N as f32 * 2.0 - 1.0);
            let r = (u * u + v * v).sqrt();
            let ring = (-((r - 0.62) / 0.1).powi(2)).exp();
            let core = 0.55 * (-(r / 0.38).powi(2)).exp();
            let fade = 1.0 - ((r - 0.88) / 0.12).clamp(0.0, 1.0);
            let a = ((ring + core) * fade).min(1.0);
            rgba[(y * N + x) * 4..][..4].copy_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    opends::dds::Image { w: N, h: N, rgba }
}

/// A soft round glow, white (tinted when drawn): the light about a bonfire.
fn soft_glow_image() -> opends::dds::Image {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let (u, v) = ((x as f32 + 0.5) / N as f32 * 2.0 - 1.0, (y as f32 + 0.5) / N as f32 * 2.0 - 1.0);
            let r = (u * u + v * v).sqrt();
            let a = (-(r / 0.45).powi(2)).exp() * (1.0 - ((r - 0.85) / 0.15).clamp(0.0, 1.0));
            rgba[(y * N + x) * 4..][..4].copy_from_slice(&[255, 255, 255, (a * 255.0) as u8]);
        }
    }
    opends::dds::Image { w: N, h: N, rgba }
}

/// Textures of the common effects archive by tpf name (`s00101`...), each None when missing.
fn sfx_textures(vfs: &Vfs, names: &[&str]) -> Vec<Option<opends::dds::Image>> {
    let files = opends::character::read_bnd(vfs, "/sfx/FRPG_SfxBnd_CommonEffects.ffxbnd.dcx").unwrap_or_default();
    names
        .iter()
        .map(|n| {
            let want = format!("{n}.tpf");
            let f = files.iter().find(|f| f.name.to_lowercase().rsplit(['\\', '/']).next() == Some(want.as_str()))?;
            let t = opends::tpf::parse(&f.data).ok()?.into_iter().next()?;
            opends::dds::decode(&t.dds).ok()
        })
        .collect()
}

/// The bonfire fire's textures and its glow, decoded once: reading the common effects archive
/// takes about 28 ms, too much to repeat on every map change. Empty if any is missing.
fn fire_images(vfs: &Vfs) -> &'static [opends::dds::Image] {
    static IMAGES: std::sync::OnceLock<Vec<opends::dds::Image>> = std::sync::OnceLock::new();
    IMAGES.get_or_init(|| {
        let mut imgs = sfx_textures(vfs, &opends::fx::FIRE_TEXTURES);
        if imgs.iter().any(Option::is_none) {
            logln!("bonfire fire textures {:?} missing: no bonfire fire", opends::fx::FIRE_TEXTURES);
            return Vec::new();
        }
        imgs.push(Some(soft_glow_image()));
        imgs.into_iter().flatten().collect()
    })
}

/// Room for this many fire sprites a frame.
const MAX_FLAMES: usize = 256;

/// The fire sprites' buffers: vertices rewritten each frame, indices for [`MAX_FLAMES`] quads.
unsafe fn upload_flame_buffers() -> GpuBatch {
    let idx: Vec<u16> = (0..MAX_FLAMES as u16).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i)).collect();
    unsafe {
        let (mut vbo, mut ibo) = (0, 0);
        gl::GenBuffers(1, &mut vbo);
        gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
        gl::BufferData(gl::ARRAY_BUFFER, (MAX_FLAMES * 4 * VERT_BYTES) as isize, std::ptr::null(), gl::DYNAMIC_DRAW);
        gl::GenBuffers(1, &mut ibo);
        gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ibo);
        gl::BufferData(gl::ELEMENT_ARRAY_BUFFER, (idx.len() * 2) as isize, idx.as_ptr() as *const _, gl::STATIC_DRAW);
        GpuBatch { vbo, ibo, lods: [(0, 6); 3], material: 0, env: 0, sky: false, lo: [0.0; 3], hi: [0.0; 3], draw: opends::map::ALL_GROUPS, part: 0, object: false, casts: false, receives: false, scatter: 0 }
    }
}

/// A flat square `half` metres from its centre each way, at the origin (drawn with
/// `u_offset` where it belongs).
unsafe fn upload_ground_quad(half: f32) -> GpuBatch {
    let v = |x: f32, z: f32, u: f32, t: f32| opends::map::Vertex { pos: [x, 0.0, z], uv0: [u, t], uv1: [u, t], nrm: [0, 127, 0, 0], tan: [127, 0, 0, 127], uv2: [u, t], col: [255; 4] };
    let verts = [v(-half, -half, 0.0, 0.0), v(half, -half, 1.0, 0.0), v(half, half, 1.0, 1.0), v(-half, half, 0.0, 1.0)];
    let idx: [u16; 6] = [0, 1, 2, 0, 2, 3];
    unsafe {
        let (mut vbo, mut ibo) = (0, 0);
        gl::GenBuffers(1, &mut vbo);
        gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
        gl::BufferData(gl::ARRAY_BUFFER, (verts.len() * VERT_BYTES) as isize, verts.as_ptr() as *const _, gl::STATIC_DRAW);
        gl::GenBuffers(1, &mut ibo);
        gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ibo);
        gl::BufferData(gl::ELEMENT_ARRAY_BUFFER, (idx.len() * 2) as isize, idx.as_ptr() as *const _, gl::STATIC_DRAW);
        GpuBatch { vbo, ibo, lods: [(0, 6); 3], material: 0, env: 0, sky: false, lo: [-half, 0.0, -half], hi: [half, 0.1, half], draw: opends::map::ALL_GROUPS, part: 0, object: false, casts: false, receives: false, scatter: 0 }
    }
}

/// One map batch's vertices and indices on the GPU.
unsafe fn upload_batch(b: &opends::map::Batch) -> GpuBatch {
    unsafe {
        let (mut vbo, mut ibo) = (0, 0);
        gl::GenBuffers(1, &mut vbo);
        gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
        gl::BufferData(gl::ARRAY_BUFFER, (b.verts.len() * VERT_BYTES) as isize, b.verts.as_ptr() as *const _, gl::STATIC_DRAW);
        gl::GenBuffers(1, &mut ibo);
        gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ibo);
        gl::BufferData(gl::ELEMENT_ARRAY_BUFFER, (b.indices.len() * 2) as isize, b.indices.as_ptr() as *const _, gl::STATIC_DRAW);
        GpuBatch { vbo, ibo, lods: b.lods, material: b.material, env: b.env, sky: b.sky, lo: b.lo, hi: b.hi, draw: b.draw, part: b.part, object: b.object, casts: b.casts, receives: b.receives, scatter: b.scatter }
    }
}

/// A neighbouring map drawn beside this one, as DS1 keeps the maps around a border loaded
/// (through the arch from the Parish, Sen's Fortress stands there, not just sky). Its map
/// pieces and objects as the prefetch prepared them, with its own textures and lighting; no
/// sky (this map's stays), no characters. Uploaded once the prefetch is ready, dropped when the
/// prefetch moves on or the hero crosses (the next session uploads that map as its own).
struct Neighbour {
    map: String,
    gl_tex: Vec<u32>,
    batches: Vec<GpuBatch>,
    materials: Vec<opends::map::SceneMaterial>,
    envs: Vec<Env>,
    scatters: Vec<opends::drawparam::Scatter>,
    opaque: Vec<usize>,
    blended: Vec<usize>,
    /// Its draw groups to show, in its own numbering: those the ConnectCollision under the
    /// hero names ([`Scene::neighbour_groups_at`]); none (hidden) off a connecting collision.
    groups: [u32; 4],
}

impl Neighbour {
    unsafe fn upload(map: &str, scene: &Scene, vfs: &Vfs, low: bool) -> Neighbour {
        let gl_tex: Vec<u32> = scene.textures.iter().map(|i| unsafe { upload_texture(Some(i), [0; 4], low) }).collect();
        let batches: Vec<GpuBatch> = scene.batches.iter().map(|b| unsafe { upload_batch(b) }).collect();
        let blend = |i: usize| scene.materials[batches[i].material].info.blend.is_blended();
        // Its fog walls are its scripts' to show; they don't run here.
        let shown = |i: usize| !batches[i].sky && !scene.materials[batches[i].material].info.fog_wall;
        let mut opaque: Vec<usize> = (0..batches.len()).filter(|&i| shown(i) && !blend(i)).collect();
        opaque.sort_by_key(|&i| (batches[i].env, batches[i].material));
        let blended = (0..batches.len()).filter(|&i| shown(i) && blend(i)).collect();
        let envs = scene.envs_for_slot(vfs, map, 0);
        logln!("neighbour {map}: {} batches, {} textures on the GPU", batches.len(), gl_tex.len());
        Neighbour { map: map.to_string(), gl_tex, batches, materials: scene.materials.clone(), envs, scatters: scene.scatters.clone(), opaque, blended, groups: [0; 4] }
    }

    unsafe fn free(&self) {
        unsafe { free_gpu(&self.gl_tex, &[], &self.batches, &[]) };
    }

    /// Keeps `slot` showing the map `prefetch` has ready: uploads it once its worker is done,
    /// drops the old one when the prefetch has moved to another map.
    fn sync(slot: &mut Option<Neighbour>, prefetch: &mut Option<Prefetch>, vfs: &Vfs, low: bool) {
        let want = prefetch.as_ref().map(|p| p.map.clone());
        if slot.as_ref().is_some_and(|n| Some(&n.map) != want.as_ref()) {
            if let Some(n) = slot.take() {
                unsafe { n.free() };
            }
        }
        if slot.is_none() {
            if let Some(p) = prefetch.as_mut() {
                let map = p.map.clone();
                if let Some(prep) = p.poll() {
                    *slot = Some(unsafe { Neighbour::upload(&map, &prep.scene, vfs, low) });
                }
            }
        }
    }
}

/// DS1's shadow map ([`opends::shadow`]): depth packed into an RGBA8 texture (as DS1 packs it,
/// and as GL 2.1 and GLES 2 can render without depth-texture extensions) with a depth buffer.
struct ShadowMap {
    fbo: u32,
    tex: u32,
    depth: u32,
}

impl ShadowMap {
    unsafe fn delete(&self) {
        unsafe {
            gl::DeleteFramebuffers(1, &self.fbo);
            gl::DeleteRenderbuffers(1, &self.depth);
            gl::DeleteTextures(1, &self.tex);
        }
    }
}

/// The shadow map, or None where framebuffers are missing or incomplete (no shadows then).
unsafe fn shadow_map() -> Option<ShadowMap> {
    let n = opends::shadow::MAP_SIZE as i32;
    let m = unsafe { render_target(n, n, false) };
    match m {
        Some(_) => logln!("shadow map {n}x{n}"),
        None => logln!("shadows off: no complete framebuffer"),
    }
    m
}

/// [?] The light scattering's fit to DS1's frames (`drawparam::ScatterFit`).
/// Fitted on Darkroot (part 2 at 9:00): the lake crop lum 40.9 against DS1's 38.3 (41 before),
/// and with the mirrored scene 39.5 (12 without the haze). rho is not pinned (Darkroot's Mie
/// multiplier is 0.15: 1 to 30 change nothing there).
const SCATTER_FIT: opends::drawparam::ScatterFit = opends::drawparam::ScatterFit { k: 100.0, rho: 1.0, e: 5.0 };

/// A w x h RGBA8 picture with its own depth buffer to draw into (`linear`: read filtered).
unsafe fn render_target(w: i32, h: i32, linear: bool) -> Option<ShadowMap> {
    if !gl::GenFramebuffers::is_loaded() || !gl::BindFramebuffer::is_loaded() || !gl::GenRenderbuffers::is_loaded() {
        return None;
    }
    unsafe {
        let (mut fbo, mut tex, mut depth) = (0, 0, 0);
        gl::GenTextures(1, &mut tex);
        gl::BindTexture(gl::TEXTURE_2D, tex);
        gl::TexImage2D(gl::TEXTURE_2D, 0, gl::RGBA as i32, w, h, 0, gl::RGBA, gl::UNSIGNED_BYTE, std::ptr::null());
        let filter = if linear { gl::LINEAR } else { gl::NEAREST };
        for (k, v) in [(gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE), (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE), (gl::TEXTURE_MAG_FILTER, filter), (gl::TEXTURE_MIN_FILTER, filter)] {
            gl::TexParameteri(gl::TEXTURE_2D, k, v as i32);
        }
        gl::GenRenderbuffers(1, &mut depth);
        gl::BindRenderbuffer(gl::RENDERBUFFER, depth);
        // GLES 2 has 16-bit depth buffers only (the shadow depth kept is the packed colour's).
        gl::RenderbufferStorage(gl::RENDERBUFFER, if cfg!(target_os = "linux") { gl::DEPTH_COMPONENT16 } else { gl::DEPTH_COMPONENT24 }, w, h);
        gl::GenFramebuffers(1, &mut fbo);
        gl::BindFramebuffer(gl::FRAMEBUFFER, fbo);
        gl::FramebufferTexture2D(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, tex, 0);
        gl::FramebufferRenderbuffer(gl::FRAMEBUFFER, gl::DEPTH_ATTACHMENT, gl::RENDERBUFFER, depth);
        let ok = gl::CheckFramebufferStatus(gl::FRAMEBUFFER) == gl::FRAMEBUFFER_COMPLETE;
        gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
        gl::BindTexture(gl::TEXTURE_2D, 0);
        let t = ShadowMap { fbo, tex, depth };
        if !ok {
            t.delete();
            return None;
        }
        Some(t)
    }
}

struct GpuBatch {
    vbo: u32,
    ibo: u32,
    lods: [(u32, u32); 3],
    material: usize,
    env: usize,
    sky: bool,
    lo: [f32; 3],
    hi: [f32; 3],
    /// Its map pieces' draw groups (`opends::map::Batch::draw`).
    draw: [u32; 4],
    /// Its map piece's entity id (`opends::map::Batch::part`), 0 none.
    part: i64,
    /// From MSB objects (`opends::map::Batch::object`).
    object: bool,
    /// Its LightScatteringBank row (`opends::map::Batch::scatter`).
    scatter: u8,
    /// Casts and receives shadows (`opends::map::Batch::casts`).
    casts: bool,
    receives: bool,
}

unsafe fn upload_texture(img: Option<&opends::dds::Image>, fallback: [u8; 4], low: bool) -> u32 {
    unsafe {
        let mut id = 0;
        gl::GenTextures(1, &mut id);
        gl::BindTexture(gl::TEXTURE_2D, id);
        gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
        let (w, h) = img.map_or((1, 1), |i| (i.w, i.h));
        match img {
            Some(i) if low => {
                let (fmt, ty, px) = if opends::dds::has_alpha(i) {
                    (gl::RGBA, gl::UNSIGNED_SHORT_4_4_4_4, opends::dds::to_rgba4444(i))
                } else {
                    (gl::RGB, gl::UNSIGNED_SHORT_5_6_5, opends::dds::to_rgb565(i))
                };
                gl::PixelStorei(gl::UNPACK_ALIGNMENT, 2);
                gl::TexImage2D(gl::TEXTURE_2D, 0, fmt as i32, w as i32, h as i32, 0, fmt, ty, px.as_ptr() as *const _);
            }
            Some(i) => {
                gl::TexImage2D(gl::TEXTURE_2D, 0, gl::RGBA as i32, w as i32, h as i32, 0, gl::RGBA, gl::UNSIGNED_BYTE, i.rgba.as_ptr() as *const _)
            }
            None => gl::TexImage2D(gl::TEXTURE_2D, 0, gl::RGBA as i32, 1, 1, 0, gl::RGBA, gl::UNSIGNED_BYTE, fallback.as_ptr() as *const _),
        }
        let pot = w.is_power_of_two() && h.is_power_of_two();
        let wrap = if pot { gl::REPEAT } else { gl::CLAMP_TO_EDGE } as i32;
        gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, wrap);
        gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, wrap);
        gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR as i32);
        if pot && w > 1 {
            gl::GenerateMipmap(gl::TEXTURE_2D);
            gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR_MIPMAP_LINEAR as i32);
        } else {
            gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as i32);
        }
        id
    }
}

unsafe fn set_env(p: &Prog, e: &Env, fog: bool) {
    unsafe {
        let v3 = |n: &str, v: [f32; 3]| gl::Uniform3f(p.u(n), v[0], v[1], v[2]);
        for (i, l) in e.lights.iter().enumerate() {
            v3(&format!("u_l{i}d"), l.dir);
            v3(&format!("u_l{i}c"), l.color);
        }
        v3("u_ambU", e.ambient_up);
        v3("u_ambD", e.ambient_down);
        v3("u_sd", e.specular.dir);
        v3("u_sc", e.specular.color);
        v3("u_envDif", if NO_ENVDIF.load(std::sync::atomic::Ordering::Relaxed) { [1.0; 3] } else { e.env_dif });
        gl::Uniform3fv(p.u("u_envCube"), 6, e.env_cube.as_ptr() as *const f32);
        gl::Uniform4f(p.u("u_fog"), e.fog.begin, e.fog.end, e.fog.max, if fog { 1.0 } else { 0.0 });
        v3("u_fogCol", e.fog.color);
        let t = if TONE.load(std::sync::atomic::Ordering::Relaxed) { e.tone } else { opends::drawparam::Tone::default() };
        v3("u_toneC", t.contrast);
        gl::Uniform4f(p.u("u_toneB"), t.brightness[0], t.brightness[1], t.brightness[2], t.saturation);
    }
}

struct GpuSkin {
    vbo: u32,
    ibo: u32,
    count: i32,
    material: usize,
    palette: Vec<u16>,
}

/// A character uploaded to the GPU; the CPU side keeps the skeleton, parts and animations.
struct GpuChar {
    chr: Character,
    batches: Vec<GpuSkin>,
    /// Diffuse texture per material.
    tex: Vec<u32>,
    /// Hollow-form texture per material (the FaceGen skin's, `CharMaterial::hollow`).
    hollow_tex: Vec<Option<u32>>,
    radius: f32,
}

unsafe fn upload_char(mut chr: Character, low: bool, white: u32, fallback: u32) -> GpuChar {
    unsafe {
        let ids: Vec<u32> = chr.textures.iter().map(|i| upload_texture(Some(i), [0; 4], low)).collect();
        let tex = chr.materials.iter().map(|m| if m.skin { white } else { m.diffuse.map_or(fallback, |i| ids[i]) }).collect();
        let hollow_tex = chr.materials.iter().map(|m| m.hollow.map(|i| ids[i])).collect();
        let batches = chr
            .batches
            .iter_mut()
            .map(|b| {
                let (mut vbo, mut ibo) = (0, 0);
                gl::GenBuffers(1, &mut vbo);
                gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
                gl::BufferData(gl::ARRAY_BUFFER, (b.verts.len() * SKIN_VERT_BYTES) as isize, b.verts.as_ptr() as *const _, gl::STATIC_DRAW);
                gl::GenBuffers(1, &mut ibo);
                gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, ibo);
                gl::BufferData(gl::ELEMENT_ARRAY_BUFFER, (b.indices.len() * 2) as isize, b.indices.as_ptr() as *const _, gl::STATIC_DRAW);
                let g = GpuSkin { vbo, ibo, count: b.indices.len() as i32, material: b.material, palette: b.palette.clone() };
                b.verts = Vec::new();
                b.indices = Vec::new();
                g
            })
            .collect();
        chr.textures = Vec::new();
        let (lo, hi) = chr.bounds;
        let radius = (0..3).map(|k| lo[k].abs().max(hi[k].abs()).powi(2)).sum::<f32>().sqrt().clamp(1.0, 30.0);
        GpuChar { chr, batches, tex, hollow_tex, radius }
    }
}

/// Skinned character pass (after opaque world geometry). Returns the number of draw calls.
#[allow(clippy::too_many_arguments)]
/// DrawParam tone correction (`OPENDS_TONE=1`). Off by default: DS1 applies it after its HDR
/// exposure, which we lack, so on our darker frames it darkens and cools them (Firelink against
/// part 1 at 12:38); it goes on with the exposure work.
static TONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// `OPENDS_NO_ENVDIF=1`: untinted lightmaps (before LightBank's envDif colour), to compare.
static NO_ENVDIF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// `OPENDS_DIR3=1`: lightmap-less map pieces and objects lit by LightBank's three directional
/// lights instead of DS1's HemEnv env cube, to compare.
static DIR3: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn hem_env() -> f32 {
    if DIR3.load(std::sync::atomic::Ordering::Relaxed) { 0.0 } else { 1.0 }
}

/// Brightness of DrawParam point lights (PointLightBank colour x colA) in DS1's per-pixel
/// formula. [?] 0.25 from part 1 at 32:38: the Burg bonfire room's wall beside the torch is 79
/// there; ours 82 at 0.25 and 134 at 1.0, without the bonfire's light. With the bonfire
/// lighting that room ([`opends::fx::bonfire_lights`]) the room's wall crop is still under
/// DS1's (68 against 89), so 0.25 doesn't overshoot. (The intro corridor, 4:42-4:50, is the
/// pre-rendered movie, so it can't serve.)
const POINT_LIGHT_GAIN: f32 = 0.25;

/// The point lights that light this frame: the 4 nearest the camera that can reach the view
/// (as `u_plPos` = position + dwindleBegin, `u_plCol` = colour + dwindleEnd).
fn pick_point_lights(lights: &[([f32; 3], opends::drawparam::PointLight)], eye: [f32; 3]) -> [[f32; 4]; 8] {
    let mut near: Vec<(f32, usize)> = lights
        .iter()
        .enumerate()
        .map(|(i, (p, l))| (((p[0] - eye[0]).powi(2) + (p[1] - eye[1]).powi(2) + (p[2] - eye[2]).powi(2)).sqrt() - l.end, i))
        .filter(|&(d, _)| d < 40.0)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let gain = std::env::var("OPENDS_PL_GAIN").ok().and_then(|g| g.parse::<f32>().ok()).unwrap_or(POINT_LIGHT_GAIN);
    let mut out = [[0.0, -1.0e6, 0.0, 0.0], [0.0, 0.0, 0.0, 0.01], [0.0, -1.0e6, 0.0, 0.0], [0.0, 0.0, 0.0, 0.01], [0.0, -1.0e6, 0.0, 0.0], [0.0, 0.0, 0.0, 0.01], [0.0, -1.0e6, 0.0, 0.0], [0.0, 0.0, 0.0, 0.01]];
    for (k, &(_, i)) in near.iter().take(4).enumerate() {
        let (p, l) = &lights[i];
        out[k * 2] = [p[0], p[1], p[2], l.begin];
        out[k * 2 + 1] = [l.color[0] * gain, l.color[1] * gain, l.color[2] * gain, l.end];
    }
    out
}

/// Uploads [`pick_point_lights`]'s 4 lights to program `p` (in use).
unsafe fn set_point_lights(p: &Prog, pl: &[[f32; 4]; 8]) {
    let pos: Vec<f32> = (0..4).flat_map(|k| pl[k * 2]).collect();
    let col: Vec<f32> = (0..4).flat_map(|k| pl[k * 2 + 1]).collect();
    unsafe {
        gl::Uniform4fv(p.u("u_plPos"), 4, pos.as_ptr());
        gl::Uniform4fv(p.u("u_plCol"), 4, col.as_ptr());
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_chars(
    p: &Prog,
    chars: &[GpuChar],
    insts: &[(usize, &[Affine], [f32; 3], opends::actor::Look)],
    mvp: &[f32; 16],
    fr: &Frustum,
    eye: [f32; 3],
    far: f32,
    env: &Env,
    lm_scale: f32,
    cull: bool,
    black: u32,
    pl: &[[f32; 4]; 8],
) -> usize {
    let mut drawn = 0;
    let mut rows: Vec<[f32; 4]> = Vec::with_capacity(opends::character::MAX_PALETTE * 3);
    // `OPENDS_NO_DISP_MASK=1`: every `#nn#` material drawn, to compare.
    static NO_MASK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let no_mask = *NO_MASK.get_or_init(|| std::env::var_os("OPENDS_NO_DISP_MASK").is_some());
    unsafe {
        gl::UseProgram(p.id);
        set_point_lights(p, pl);
        gl::UniformMatrix4fv(p.u("u_mvp"), 1, gl::FALSE, mvp.as_ptr());
        gl::Uniform3f(p.u("u_eye"), eye[0], eye[1], eye[2]);
        gl::Uniform1i(p.u("u_tex"), 0);
        gl::Uniform1i(p.u("u_lm"), 1);
        gl::Uniform1f(p.u("u_useLm"), 0.0);
        gl::Uniform1f(p.u("u_lmScale"), lm_scale);
        gl::Uniform1f(p.u("u_alpha"), 1.0);
        set_env(p, env, true);
        // Characters keep LightBank's three directionals (HemDir3): DS1's hero in Oscar's cell
        // is lit bright from above (part 1 at 9:08), as the collision row's 5.0 light gives.
        gl::Uniform1f(p.u("u_hemEnv"), 0.0);
        gl::ActiveTexture(gl::TEXTURE1);
        gl::BindTexture(gl::TEXTURE_2D, black);
        gl::ActiveTexture(gl::TEXTURE0);
        for &(ci, skin, pos, look) in insts {
            let (alpha, ash) = (look.alpha, look.ash);
            let g = &chars[ci];
            // A dying NPC fading out (its death clip's opacity keys), a phantom.
            if alpha < 1.0 {
                gl::Enable(gl::BLEND);
                gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
            }
            gl::Uniform1f(p.u("u_alpha"), alpha);
            gl::Uniform1f(p.u("u_ash"), ash);
            let r = g.radius;
            if !fr.intersects_aabb([pos[0] - r, pos[1] - r, pos[2] - r], [pos[0] + r, pos[1] + r, pos[2] + r]) {
                continue;
            }
            if (0..3).map(|k| (pos[k] - eye[k]).powi(2)).sum::<f32>().sqrt() - r > far {
                continue;
            }
            for b in &g.batches {
                let m = &g.chr.materials[b.material];
                // Its display masks: `#nn#` materials show only with bit nn (a cut tail is gone).
                if !no_mask && m.mask.is_some_and(|bit| look.mask & (1u64 << bit) == 0) {
                    continue;
                }
                palette_rows(&b.palette, skin, &mut rows);
                gl::Uniform4fv(p.u("u_bones"), rows.len() as i32, rows.as_ptr() as *const f32);
                let hollow = g.hollow_tex[b.material].filter(|_| g.chr.hollow);
                gl::BindTexture(gl::TEXTURE_2D, hollow.unwrap_or(g.tex[b.material]));
                gl::Uniform1f(p.u("u_lit"), m.info.lit as i32 as f32);
                let k = m.info.diffuse_power;
                gl::Uniform3f(p.u("u_tint"), m.tint[0] * k, m.tint[1] * k, m.tint[2] * k);
                // Characters have no sorted transparency pass: blended materials become cut-outs.
                gl::Uniform1f(p.u("u_alphaRef"), if m.info.blend == Blend::Opaque { -1.0 } else { 0.5 });
                if cull && !m.two_sided {
                    gl::Enable(gl::CULL_FACE);
                } else {
                    gl::Disable(gl::CULL_FACE);
                }
                gl::BindBuffer(gl::ARRAY_BUFFER, b.vbo);
                gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, b.ibo);
                let s = SKIN_VERT_BYTES as i32;
                gl::VertexAttribPointer(0, 3, gl::FLOAT, gl::FALSE, s, std::ptr::null());
                gl::VertexAttribPointer(1, 2, gl::FLOAT, gl::FALSE, s, 12 as *const _);
                gl::VertexAttribPointer(2, 4, gl::BYTE, gl::TRUE, s, 20 as *const _);
                gl::VertexAttribPointer(3, 4, gl::UNSIGNED_BYTE, gl::FALSE, s, 24 as *const _);
                gl::VertexAttribPointer(4, 4, gl::UNSIGNED_BYTE, gl::TRUE, s, 28 as *const _);
                gl::DrawElements(gl::TRIANGLES, b.count, gl::UNSIGNED_SHORT, std::ptr::null());
                drawn += 1;
            }
            if alpha < 1.0 {
                gl::Disable(gl::BLEND);
            }
        }
        gl::Uniform1f(p.u("u_alpha"), 1.0);
        gl::Uniform1f(p.u("u_ash"), 0.0);
    }
    drawn
}

const HUD_VS: &str = "attribute vec2 a_pos; attribute vec4 a_col; attribute vec2 a_uv; varying vec4 v_col; varying vec2 v_uv;
void main(){ v_col = a_col; v_uv = a_uv; gl_Position = vec4(a_pos, 0.0, 1.0); }";
const HUD_FS: &str = "#ifdef GL_ES
precision mediump float;
#endif
uniform sampler2D u_tex; uniform float u_textured; varying vec4 v_col; varying vec2 v_uv;
void main(){ vec4 c = v_col; if (u_textured > 0.5) { c *= texture2D(u_tex, v_uv); } gl_FragColor = c; }";
const HUD_UNIFORMS: [&str; 2] = ["u_tex", "u_textured"];
/// Floats per HUD vertex: position (NDC), colour, texture coordinate.
const HUD_VERTEX: usize = 8;

/// A HUD rectangle: pixels (x0, y0, x1, y1) from the top-left corner, and its RGBA colour.
type HudRect = ([f32; 4], [f32; 4]);
/// An item icon drawn into a rectangle, tinted.
type HudIcon = (i64, [f32; 4], [f32; 4]);

/// Item icons as small GL textures, cropped from the menu sheets on first use.
struct HudIcons {
    icons: opends::icons::Icons,
    tex: HashMap<i64, Option<u32>>,
    /// The game fonts' texture pages (menu font, then subtitle font) until uploaded, and their
    /// textures after.
    font_pages: Vec<opends::dds::Image>,
    font_tex: Vec<u32>,
    /// The menu TPFs' textures (DDS) by name, decoded and uploaded on first use by TEXI index.
    menu_src: HashMap<String, Vec<u8>>,
    menu_tex: HashMap<usize, Option<(u32, f32, f32)>>,
}

impl HudIcons {
    /// `game_font` loads the game's own fonts (and makes [`UI_FONTS`] use them); without it,
    /// or when they cannot be read, text uses the built-in bitmap font.
    fn new(vfs: &Vfs, game_font: bool) -> HudIcons {
        let mut font_pages = Vec::new();
        let mut menu_src = HashMap::new();
        if game_font {
            match opends::drb::Drb::load(vfs) {
                Ok(drb) => {
                    // The movie and model render targets are filled at run time.
                    menu_src = opends::icons::menu_textures(vfs, |n| !n.starts_with("SYSTEX"));
                    let _ = MENU_DRB.set(drb);
                }
                Err(e) => logln!("menu layout unavailable ({e}): built-in HUD"),
            }
            match (opends::ccm::Font::load(vfs, "English", "dsfont24"), opends::ccm::Font::load(vfs, "English", "talkfont24")) {
                (Ok(menu), Ok(talk)) => {
                    let offset = [0, menu.pages.len()];
                    font_pages.extend(menu.pages);
                    font_pages.extend(talk.pages);
                    let _ = UI_FONTS.set(UiFonts { faces: [menu.ccm, talk.ccm], offset });
                }
                (menu, talk) => logln!("game fonts unavailable ({:?} / {:?}): bitmap font", menu.err().map(|e| e.to_string()), talk.err().map(|e| e.to_string())),
            }
        }
        // Halved icons: crisp at the R36S's 640x480 and the requested low-res look.
        HudIcons { icons: opends::icons::Icons::load(vfs, true), tex: HashMap::new(), font_pages, font_tex: Vec::new(), menu_src, menu_tex: HashMap::new() }
    }

    /// Texture of menu.drb's texture `i` (TEXI index) and its size.
    unsafe fn menu_tex(&mut self, i: usize) -> Option<(u32, f32, f32)> {
        if let Some(t) = self.menu_tex.get(&i) {
            return *t;
        }
        let name = MENU_DRB.get()?.textures.get(i)?;
        let img = self.menu_src.remove(name).and_then(|d| opends::dds::decode(&d).ok());
        let t = img.map(|img| (unsafe { upload_texture(Some(&img), [0; 4], false) }, img.w as f32, img.h as f32));
        self.menu_tex.insert(i, t);
        t
    }

    /// Texture of font page `page` (uploads all pages on first use). Bilinear without mipmaps:
    /// at 480p the text is drawn at 2/3 size, where mipmaps would blur the subtitle font's
    /// black outline into its white strokes.
    unsafe fn font_tex(&mut self, page: usize) -> Option<u32> {
        if self.font_tex.is_empty() && !self.font_pages.is_empty() {
            self.font_tex = self
                .font_pages
                .iter()
                .map(|p| unsafe {
                    let t = upload_texture(Some(p), [0; 4], false);
                    gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as i32);
                    t
                })
                .collect();
            self.font_pages = Vec::new();
        }
        self.font_tex.get(page).copied()
    }

    unsafe fn tex(&mut self, icon: i64) -> Option<u32> {
        if let Some(t) = self.tex.get(&icon) {
            return *t;
        }
        let t = self.icons.get(icon).map(|img| unsafe { Self::upload(img) });
        self.tex.insert(icon, t);
        t
    }

    /// Nearest-filtered RGBA texture (NPOT is fine: clamped, no mipmaps).
    unsafe fn upload(img: &opends::dds::Image) -> u32 {
        unsafe {
            let mut id = 0;
            gl::GenTextures(1, &mut id);
            gl::BindTexture(gl::TEXTURE_2D, id);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            gl::TexImage2D(gl::TEXTURE_2D, 0, gl::RGBA as i32, img.w as i32, img.h as i32, 0, gl::RGBA, gl::UNSIGNED_BYTE, img.rgba.as_ptr() as *const _);
            for (k, v) in [(gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE), (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE), (gl::TEXTURE_MAG_FILTER, gl::NEAREST), (gl::TEXTURE_MIN_FILTER, gl::NEAREST)] {
                gl::TexParameteri(gl::TEXTURE_2D, k, v as i32);
            }
            id
        }
    }

    /// Registers a picture that is not an item icon (the title logo) under a negative `key`.
    unsafe fn insert_image(&mut self, key: i64, img: &opends::dds::Image) {
        let t = unsafe { Self::upload(img) };
        if let Some(Some(old)) = self.tex.insert(key, Some(t)) {
            unsafe { gl::DeleteTextures(1, &old) };
        }
    }

    unsafe fn remove(&mut self, key: i64) {
        if let Some(Some(t)) = self.tex.remove(&key) {
            unsafe { gl::DeleteTextures(1, &t) };
        }
    }
}

/// Flat-colour screen rectangles: HP/stamina bars, enemy health, death fade.
struct Hud {
    prog: Prog,
    vbo: u32,
}

impl Hud {
    unsafe fn new() -> Hud {
        unsafe {
            let prog = Prog::build(HUD_VS, HUD_FS, &["a_pos", "a_col", "a_uv"], &HUD_UNIFORMS);
            let mut vbo = 0;
            gl::GenBuffers(1, &mut vbo);
            Hud { prog, vbo }
        }
    }

    /// Draws `below`, then the icons, then `above`, then the text over all of them.
    unsafe fn draw_layers(&self, icons: &mut HudIcons, l: &Layers, w: u32, h: u32) {
        unsafe {
            self.draw(&l.below, w, h);
            // Menu-texture sprites in their order, one draw per run of the same texture and blend.
            let mut k = 0;
            while k < l.sprites.len() {
                let (tex, add) = (l.sprites[k].0, l.sprites[k].4);
                let n = l.sprites[k..].iter().take_while(|s| s.0 == tex && s.4 == add).count();
                let run = &l.sprites[k..k + n];
                k += n;
                if tex == usize::MAX {
                    // Untextured (MonoRects and gradients kept in order with the sprites).
                    let rects: Vec<HudRect> = run.iter().map(|s| (s.1, s.3)).collect();
                    self.batch_blend(&rects, None, false, add, w, h);
                    continue;
                }
                let Some((t, tw, th)) = icons.menu_tex(tex) else { continue };
                let (rects, uvs): (Vec<HudRect>, Vec<[f32; 4]>) = run.iter().map(|s| ((s.1, s.3), [s.2[0] / tw, s.2[1] / th, s.2[2] / tw, s.2[3] / th])).unzip();
                let orient: Vec<u8> = run.iter().map(|s| s.5).collect();
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindTexture(gl::TEXTURE_2D, t);
                self.batch_turned(&rects, Some(&uvs), Some(&orient), true, add, w, h);
            }
            let mut textured = Vec::new();
            for (icon, r, c) in &l.icons {
                if let Some(t) = icons.tex(*icon) {
                    textured.push((t, (*r, *c)));
                }
            }
            if !textured.is_empty() {
                gl::ActiveTexture(gl::TEXTURE0);
                // One draw per icon texture (a few dozen at most).
                for (t, rc) in &textured {
                    gl::BindTexture(gl::TEXTURE_2D, *t);
                    self.batch(std::slice::from_ref(rc), None, true, w, h);
                }
            }
            self.draw(&l.above, w, h);
            // Text: one draw per font page, in order within a page.
            let pages = l.glyphs.iter().map(|g| g.0 + 1).max().unwrap_or(0);
            for page in 0..pages {
                let (rects, uvs): (Vec<HudRect>, Vec<[f32; 4]>) = l.glyphs.iter().filter(|g| g.0 == page).map(|g| ((g.1, g.3), g.2)).unzip();
                if rects.is_empty() {
                    continue;
                }
                let Some(t) = icons.font_tex(page) else { continue };
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindTexture(gl::TEXTURE_2D, t);
                self.batch(&rects, Some(&uvs), true, w, h);
            }
            if let Some(o) = &l.over {
                self.draw_layers(icons, o, w, h);
            }
        }
    }

    /// Draws `(rect, rgba)` pairs; rects are pixels (x0, y0, x1, y1) from the top-left corner.
    /// All of them go in one draw call: menus are thousands of font rects, too many separate
    /// calls for the R36S's CPU.
    unsafe fn draw(&self, rects: &[HudRect], w: u32, h: u32) {
        unsafe { self.batch(rects, None, false, w, h) }
    }

    /// `uv`: each rect's texture coordinates (u0, v0, u1, v1); by default the whole texture.
    unsafe fn batch(&self, rects: &[HudRect], uv: Option<&[[f32; 4]]>, textured: bool, w: u32, h: u32) {
        unsafe { self.batch_blend(rects, uv, textured, false, w, h) }
    }

    /// `add`: additive blending (DRB sprites flagged 0x200: glows).
    unsafe fn batch_blend(&self, rects: &[HudRect], uv: Option<&[[f32; 4]]>, textured: bool, add: bool, w: u32, h: u32) {
        unsafe { self.batch_turned(rects, uv, None, textured, add, w, h) }
    }

    /// `orient`: per rect, turn / mirror its texel rect (see [`HudSprite`]).
    #[allow(clippy::too_many_arguments)]
    unsafe fn batch_turned(&self, rects: &[HudRect], uv: Option<&[[f32; 4]]>, orient: Option<&[u8]>, textured: bool, add: bool, w: u32, h: u32) {
        if rects.is_empty() {
            return;
        }
        let (w, h) = (w as f32, h as f32);
        let mut v: Vec<f32> = Vec::with_capacity(rects.len() * 6 * HUD_VERTEX);
        for (i, (r, c)) in rects.iter().enumerate() {
            let (x0, x1, y0, y1) = (r[0] / w * 2.0 - 1.0, r[2] / w * 2.0 - 1.0, 1.0 - r[1] / h * 2.0, 1.0 - r[3] / h * 2.0);
            let q = uv.map_or([0.0, 0.0, 1.0, 1.0], |u| u[i]);
            // Texture corners for the screen corners top-left, top-right, bottom-right, bottom-left.
            let mut k = [(q[0], q[1]), (q[2], q[1]), (q[2], q[3]), (q[0], q[3])];
            let o = orient.map_or(0, |o| o[i]);
            if o & 1 != 0 {
                k = [k[3], k[0], k[1], k[2]];
            }
            // menu.drb's sprite flags: 0x10 turn clockwise, 0x20 turn 180 degrees, 0x40 flip
            // up-down, 0x80 flip left-right (the left arrows and the left-hand icon).
            if o & 2 != 0 {
                k = [k[2], k[3], k[0], k[1]];
            }
            if o & 4 != 0 {
                k = [k[3], k[2], k[1], k[0]];
            }
            if o & 8 != 0 {
                k = [k[1], k[0], k[3], k[2]];
            }
            for (x, y, (u, t)) in [(x0, y0, k[0]), (x1, y0, k[1]), (x1, y1, k[2]), (x0, y0, k[0]), (x1, y1, k[2]), (x0, y1, k[3])] {
                v.extend_from_slice(&[x, y, c[0], c[1], c[2], c[3], u, t]);
            }
        }
        let stride = (HUD_VERTEX * 4) as i32;
        unsafe {
            gl::UseProgram(self.prog.id);
            gl::Disable(gl::DEPTH_TEST);
            gl::Disable(gl::CULL_FACE);
            gl::Enable(gl::BLEND);
            gl::BlendFunc(gl::SRC_ALPHA, if add { gl::ONE } else { gl::ONE_MINUS_SRC_ALPHA });
            for i in 3..5 {
                gl::DisableVertexAttribArray(i);
            }
            gl::BindBuffer(gl::ARRAY_BUFFER, self.vbo);
            gl::BufferData(gl::ARRAY_BUFFER, (v.len() * 4) as isize, v.as_ptr() as *const _, gl::STREAM_DRAW);
            for (i, (n, off)) in [(2, 0), (4, 2), (2, 6)].into_iter().enumerate() {
                gl::EnableVertexAttribArray(i as u32);
                gl::VertexAttribPointer(i as u32, n, gl::FLOAT, gl::FALSE, stride, (off * 4) as *const _);
            }
            gl::Uniform1i(self.prog.u("u_tex"), 0);
            gl::Uniform1f(self.prog.u("u_textured"), if textured { 1.0 } else { 0.0 });
            gl::DrawArrays(gl::TRIANGLES, 0, (rects.len() * 6) as i32);
            gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
            // Leave only attribute 0 enabled, as the other renderers expect.
            gl::DisableVertexAttribArray(1);
            gl::DisableVertexAttribArray(2);
            gl::Disable(gl::BLEND);
            gl::Enable(gl::DEPTH_TEST);
        }
    }
}

/// Removes newly broken objects' collision and re-uploads collapsing object geometry.
fn sync_breakables(world: &mut World, parts: &[opends::map::ObjectPart], collider: &mut Collider, gpu: &[GpuBatch], orig: &[Vec<(usize, u32, Vec<opends::map::Vertex>)>], done: &mut [bool]) {
    for i in world.broken.drain(..) {
        collider.remove(parts[world.breakables[i].part].tris.clone());
    }
    for (i, b) in world.breakables.iter().enumerate() {
        if b.intact() || done[i] {
            continue;
        }
        done[i] = b.state == opends::dynamic::BreakState::Gone;
        for (bi, start, verts) in &orig[i] {
            let moved: Vec<opends::map::Vertex> = verts.iter().map(|v| opends::map::Vertex { pos: b.deform(v.pos), ..*v }).collect();
            unsafe {
                gl::BindBuffer(gl::ARRAY_BUFFER, gpu[*bi].vbo);
                gl::BufferSubData(gl::ARRAY_BUFFER, (*start as usize * VERT_BYTES) as isize, (moved.len() * VERT_BYTES) as isize, moved.as_ptr() as *const _);
            }
        }
    }
}

/// The far plane drawn in `map`. [?] Temporary: the Asylum's backdrop (the storm clouds
/// m9100B1/m9000B1 and A19_mountains, 1.4-2.7 km out, none of them `_LS`) needs about 5 km to
/// show DS1's dark storm sky (part 1 at 11:20: top band 49 against the video's 50-65; a
/// corridor screenshot is grey too). Other maps keep `far` until LightScatteringBank lights
/// theirs: Firelink's far ring turns teal.
fn view_far(map: &str, far: f32) -> f32 {
    if map.starts_with("m18_01") { far.max(ASYLUM_FAR) } else { far }
}
const ASYLUM_FAR: f32 = 5000.0;

/// One frame of map events. Returns the interact press left over for the hero (ladders).
#[allow(clippy::too_many_arguments)]
fn step_events(vm: &mut opends::event::Events, host: &mut opends::mapevent::Host, world: &mut World, flags: &mut opends::talk::Flags, interact: bool, dt: f32, deaths: &mut u32, collider: &Collider) -> bool {
    // The collision triangle under the hero's feet (`IfPlayerStandingOnHit`).
    host.standing = world.hero.as_ref().and_then(|(_, h)| {
        let p = h.body.pos;
        collider.surfaces(p[0], p[2], p[1] + 0.3, 0.6).into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).map(|s| s.1)
    });
    world.rest_frame(host.rested);
    if world.deaths != *deaths || host.rested {
        logln!("events: map reload ({})", if host.rested { "rest" } else { "death" });
        *deaths = world.deaths;
        host.rested = false;
        host.reload(world);
        vm.reload(flags);
    }
    host.begin_frame(interact);
    vm.update(dt, flags, &mut opends::mapevent::Bind { host: &mut *host, world: &mut *world });
    host.end_frame(world, flags, dt);
    host.interact
}

/// Original vertices of objects that events can hide or swing open (their collision is kept
/// by `mapevent::EventCollision`).
#[derive(Default)]
struct EventGeo {
    verts: HashMap<usize, Vec<(usize, u32, Vec<opends::map::Vertex>)>>,
    /// Bone per vertex, per vertex range, of animated objects.
    bones: HashMap<usize, Vec<Vec<u8>>>,
    /// Skinned vertices, per vertex range, of animated objects (corpses, crows, rats).
    skin: HashMap<usize, Vec<Vec<opends::map::SkinVert>>>,
    collision: opends::mapevent::EventCollision,
}

/// Applies event object changes (hidden objects, opening doors) to vertex buffers and collision.
fn sync_events(host: &mut opends::mapevent::Host, geo: &EventGeo, collider: &mut Collider, gpu: &[GpuBatch]) {
    let objs: Vec<usize> = std::mem::take(&mut host.dirty).into_iter().collect();
    geo.collision.sync(host, &objs, collider);
    for &obj in &objs {
        // Object animation: every vertex follows its bone, or blends its bones when skinned.
        let motion = host.bone_motion(obj);
        let (bones, skin) = (geo.bones.get(&obj), geo.skin.get(&obj));
        for (r, (bi, start, verts)) in geo.verts.get(&obj).into_iter().flatten().enumerate() {
            let vb = bones.and_then(|b| b.get(r));
            let vs = skin.and_then(|s| s.get(r)).filter(|s| !s.is_empty());
            let follow = |k: usize, p: [f32; 3]| match &motion {
                Some(m) => opends::map::follow_bones(m, vb.and_then(|b| b.get(k)).copied(), vs.and_then(|s| s.get(k)), p),
                None => p,
            };
            let moved: Vec<opends::map::Vertex> = verts.iter().enumerate().map(|(k, v)| opends::map::Vertex { pos: host.transform(obj, follow(k, v.pos)), ..*v }).collect();
            unsafe {
                gl::BindBuffer(gl::ARRAY_BUFFER, gpu[*bi].vbo);
                gl::BufferSubData(gl::ARRAY_BUFFER, (*start as usize * VERT_BYTES) as isize, (moved.len() * VERT_BYTES) as isize, moved.as_ptr() as *const _);
            }
        }
    }
}

/// Text of an event prompt/message.
fn prompt_text(p: &opends::mapevent::Prompt, text: &opends::talk::TalkText, names: &opends::inventory::ItemNames) -> String {
    match p {
        opends::mapevent::Prompt::Msg(id) => text.menu(*id as i32).map(|s| opends::talk::expand_tags(&s.replace('\n', " "), names)).unwrap_or_else(|| format!("Message {id}")),
        // Floor messages keep their lines ("<?cancel?> : Backstep" / "Left stick + ...").
        opends::mapevent::Prompt::Floor(id) => text.floor(*id as i32).map(|s| opends::talk::expand_tags(s, names)).unwrap_or_else(|| format!("Message {id}")),
        opends::mapevent::Prompt::Text(s) => s.to_string(),
        opends::mapevent::Prompt::Owned(s) => s.clone(),
        opends::mapevent::Prompt::Named(id, name) => match text.menu(*id as i32) {
            Some(s) => s.replace("<?joinName?>", name).replace("<?deadName?>", name).replace('\n', " "),
            None => format!("Message {id}: {name}"),
        },
    }
}

/// HUD for event output: interaction prompt, messages, banner and boss bars.
fn event_rects(l: &mut Layers, host: &opends::mapevent::Host, world: &World, text: &opends::talk::TalkText, prompt: bool, w: u32, h: u32) {
    let ui = opends::ui::Layout::new(w, h);
    let (wf, hf, px, lh) = (ui.w, ui.h, ui.px, ui.lh);
    let white = [0.92, 0.9, 0.85, 1.0];
    let boxed = |l: &mut Layers, s: &str, y: f32| {
        let s = clip_w(s, wf * 0.95, px);
        l.boxed(&s, ((wf - tw(&s, px)) / 2.0).round(), y, px, white, 0.6);
    };
    // DS1's one band at the foot of the screen (menu.drb F03, part 1 6:07-6:13): the item
    // box's "OK" once it has been up a moment, else the latest event message ("Used Dungeon
    // Cell Key"), else the action prompt ("(A):Read message").
    use opends::mapevent::Band;
    let is_floor = |m: &opends::mapevent::Prompt| matches!(m, opends::mapevent::Prompt::Floor(_));
    let band = host.ui.band(prompt).map(|b| match b {
        Band::Ok => action_guide("OK"),
        Band::Message(m) => prompt_text(m, text, &world.names),
        Band::Action(p) => action_guide(&prompt_text(p, text, &world.names)),
    });
    if let Some(s) = &band {
        if !drb_band(l, s, w, h) {
            boxed(l, s, hf * 0.7);
        }
    }
    // The latest floor message read: DS1's message dialog up top (else boxed lines).
    let floor = host.ui.messages.iter().rev().find(|m| is_floor(&m.0)).map(|m| prompt_text(&m.0, text, &world.names));
    let drawn = floor.as_ref().is_some_and(|s| drb_floor_message(l, s, w, h));
    for (i, (m, _)) in host.ui.messages.iter().filter(|m| is_floor(&m.0) && !drawn).enumerate() {
        for (k, s) in wrap_w(Face::Menu, &prompt_text(m, text, &world.names), wf * 0.8, px).iter().enumerate() {
            boxed(l, s, hf * 0.25 + (i * 2 + k) as f32 * lh);
        }
    }
    if !host.ui.got.is_empty() && !drb_got(l, world, &host.ui.got, w, h) {
        boxed(l, &format!("Obtained: {}", opends::inventory::describe(&world.names, &host.ui.got)), hf * 0.6);
    }
    // The name of the place just stepped into (every place id has its sprite).
    if let Some((id, t)) = host.ui.place_banner {
        drb_place_banner(l, id, opends::mapevent::place_alpha(t).unwrap_or(0.0), w, h);
    }
    if let Some((kind, t)) = host.ui.banner {
        let s = opends::mapevent::banner_text(kind);
        let a = (t / 0.5).min(1.0);
        if banner_dialog(kind).is_some_and(|d| drb_banner(l, d, a, w, h)) {
        } else if !s.is_empty() {
            let a = (t / 0.5).min(1.0);
            l.above.push(([0.0, hf * 0.42, wf, hf * 0.58], [0.0, 0.0, 0.0, 0.6 * a]));
            let big = px * 2.0;
            let x = (wf - tw(s, big)) / 2.0;
            l.text(s, x, hf * 0.5 - opends::font::HEIGHT * big / 2.0, big, [0.95, 0.8, 0.35, a]);
        }
    }
    // "Summon this phantom?" (a summon sign touched), over everything.
    if host.sign_question.is_some() {
        let xf = Xf::new(w, h, Anchor::Middle);
        let q = text.menu(opends::mapevent::MSG_SIGN_ASK as i32).unwrap_or("Summon this phantom?");
        let mut o = Layers::default();
        drb_question(&mut o, &xf, q, ["OK", "CANCEL"], host.sign_sel);
        l.over = Some(Box::new(o));
    }
    for (i, (e, name)) in host.ui.boss_bars.iter().enumerate() {
        let Some(n) = world.npcs.iter().find(|n| n.entity as i64 == *e) else { continue };
        let (len, y) = (wf * 0.6, hf - (110.0 + i as f32 * 26.0) * px / 2.0);
        let title = world.names.npc(*name).or_else(|| text.menu(*name as i32)).unwrap_or("Boss").to_string();
        if drb_boss_bar(l, i, &title, n.stats.hp / n.stats.max_hp.max(1.0), w, h) {
            continue;
        }
        l.text(&title, (wf - len) / 2.0, y - lh, px, white);
        hud_bar(&mut l.above, (wf - len) / 2.0, y, len, 4.0 * px, n.stats.hp / n.stats.max_hp.max(1.0), [0.7, 0.1, 0.08, 0.95]);
    }
}

/// DS1's band at the foot of the screen (menu.drb F03-00; F03-01 when the text takes two
/// lines): the action prompt, the item box's "OK" and timed event messages. False without the
/// layout.
fn drb_band(l: &mut Layers, s: &str, w: u32, h: u32) -> bool {
    let v = drb_dialog("F03");
    let Some(one) = el(v, "F03-00/text_message") else { return false };
    let xf = Xf::new(w, h, Anchor::Bottom);
    let (align, scale) = drb_font(one);
    let px = xf.px() * scale;
    let r = xf.rect(one.rect);
    let lines = wrap_w(Face::Menu, s, r[2] - r[0], px);
    let (dlg, rows) = if lines.len() > 1 { ("F03-01", ["F03-01/text_message", "F03-01/text_key-guide"]) } else { ("F03-00", ["F03-00/text_message", ""]) };
    // The grey-out pieces dim the band while its action is unavailable: not drawn.
    for p in v.iter().filter(|p| p.path.starts_with(&format!("{dlg}/")) && !p.path.contains("F03_grayout") && !p.path.contains("/text_")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    for (line, row) in lines.iter().zip(rows) {
        if let Some(t) = el(v, row) {
            l.text_box(line, xf.rect(t.rect), px, align, MENU_TEXT);
        }
    }
    true
}

/// A floor message being read, as DS1's message dialog (menu.drb F14_00) lays it out: the
/// parchment across the top of the screen in its frame, the developers' medal
/// (`medal_rank_icon_tutorial`) and the message's lines beside it. [?] Its rating rows
/// (Recommend / Poor / Cancel, the question above the medal) are for players' messages online
/// and stay hidden: no recording shows a message being read. False without the layout.
fn drb_floor_message(l: &mut Layers, s: &str, w: u32, h: u32) -> bool {
    let v = drb_dialog("F14");
    let Some(t) = el(v, "F14_00/message/text_param_message") else { return false };
    let xf = Xf::new(w, h, Anchor::Top);
    let rating = |p: &str| p.contains("/line_") || p.contains("cursor") || p.contains("evaluate") || p.ends_with("text_cancel") || p.ends_with("text_question");
    for p in v.iter().filter(|p| p.path.starts_with("F14_00/F14_parchment_message/") && !rating(&p.path)) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    l.drb_at(v, "F14_00/message/medal_rank_kage", &xf, 1.0);
    l.drb_at(v, "F14_00/message/medal_rank_icon_tutorial", &xf, 1.0);
    // The text box runs past the frame (1283, a scrolling text): kept inside it (1150).
    let r = t.rect;
    let r = xf.rect([r[0], r[1], r[2].min(1150.0), r[3]]);
    let px = xf.px();
    let lines: Vec<String> = s.lines().flat_map(|line| wrap_w(Face::Menu, line, r[2] - r[0], px)).collect();
    let lh = (r[3] - r[1]) / lines.len().max(2) as f32;
    let top = (r[1] + r[3]) / 2.0 - lh * lines.len() as f32 / 2.0;
    for (i, line) in lines.iter().enumerate() {
        let y = top + i as f32 * lh;
        l.text_box(line, [r[0], y, r[2], y + lh], px, 0, MENU_TEXT);
    }
    true
}

/// DS1's item box (menu.drb F25): a row per item obtained, the first at the bottom
/// (F25_item0) and the next four stacked above it, each with the item's icon, name and count
/// (the rows' F25_text_line_02; its _00/_01 variants overlap it and stay hidden). False
/// without the layout.
fn drb_got(l: &mut Layers, world: &World, items: &[opends::inventory::Item], w: u32, h: u32) -> bool {
    const ROWS: usize = 5;
    let v = drb_dialog("F25");
    if el(v, "F25-00/F25_item0/line00/F25_text_line_02/text_name").is_none() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Bottom);
    for (k, it) in items.iter().take(ROWS).enumerate() {
        let row = format!("F25-00/F25_item{k}/");
        let line = format!("{row}line00/F25_text_line_02/");
        for p in v.iter().filter(|p| p.path.starts_with(&row) && (!p.path.contains("/line00/") || p.path.starts_with(&line)) && !p.path.contains("/text_") && !p.path.ends_with("/icon")) {
            l.drb(p, xf.rect(p.rect), 1.0);
        }
        if let (Some(i), Some(p)) = (opends::icons::icon_id(&world.params, it.kind, it.id, false), el(v, &format!("{line}icon"))) {
            l.icons.push((i, xf.rect(p.rect), [1.0; 4]));
        }
        if let Some(t) = el(v, &format!("{line}text_name")) {
            l.drb_text(t, &xf, [0.0; 2], &world.names.name(it.kind, it.id));
        }
        // The Estus Flask counts its charges ("Estus Flask 5", part 1 8:59).
        let estus = it.kind == opends::inventory::ItemKind::Goods && it.id == opends::equip::ESTUS;
        let n = world.hero.as_ref().filter(|_| estus).map_or(it.num as i64, |(_, h)| h.estus.max as i64);
        if let Some(t) = el(v, &format!("{line}text_num")) {
            l.drb_text(t, &xf, [0.0; 2], &n.to_string());
        }
    }
    true
}

/// DS1's quick-slot cross, bottom left: spell (up), left hand, right hand, and the quick
/// item (down) with its count and name.
fn quick_slots(l: &mut Layers, world: &World, w: u32, h: u32) {
    use opends::{equip, icons::icon_id, inventory::ItemKind};
    let (mut below, mut quads) = (Vec::new(), Vec::new());
    let Some((_, hero)) = &world.hero else { return };
    if hero.dead() || hud_hidden(world) {
        return;
    }
    let ui = opends::ui::Layout::new(w, h);
    let (px, b) = (ui.px, ui.s.round().max(1.0));
    let size = (46.0 * ui.s).round().max(14.0);
    let (cx, cy) = (ui.margin() * 2.0 + size * 1.5, ui.h - ui.margin() - ui.lh - size * 1.5);
    let gold = [0.66, 0.56, 0.36, 0.95];
    let white = [0.92, 0.9, 0.85, 1.0];
    let mut slot = |x: f32, y: f32, icon: Option<i64>| -> [f32; 4] {
        let r = [(x - size / 2.0).round(), (y - size / 2.0).round(), (x + size / 2.0).round(), (y + size / 2.0).round()];
        below.push(([r[0] - b, r[1] - b, r[2] + b, r[3] + b], gold));
        below.push((r, [0.04, 0.035, 0.03, 0.7]));
        if let Some(i) = icon {
            // Icon cells are 82x92: fit the height, centre the width.
            let iw = ((size - 2.0 * b) * 82.0 / 92.0).round();
            let x0 = (x - iw / 2.0).round();
            quads.push((i, [x0, r[1] + b, x0 + iw, r[3] - b], [1.0; 4]));
        }
        r
    };
    let hand = |s: usize| Some(world.equipment.ids[s]).filter(|&id| !equip::is_bare(s, id)).and_then(|id| icon_id(&world.params, ItemKind::Weapon, id, false));
    // The attuned spell: icon, casts left, name, and whether a hand holds its catalyst (DS1
    // dims it otherwise: the Pyromancer's Fireball until he takes up the flame, part 1, 6:09).
    let spell = world.equipment.current_spell().map(|(k, id)| (icon_id(&world.params, ItemKind::Goods, id, false), world.equipment.casts[k], world.names.spell_name(id), world.equipment.can_cast(&world.params, id)));
    let spell_icon = spell.as_ref().and_then(|s| s.0);
    {
        let quick = world.quick_item();
        let estus = quick == equip::ESTUS;
        // All usable-item slots empty (or only an Estus Flask not yet found).
        let none = quick < 0 || estus && hero.estus.max == 0;
        let shown = if estus && hero.estus.charges == 0 { 200 } else { quick };
        let item = (!none).then(|| icon_id(&world.params, ItemKind::Goods, shown, false)).flatten();
        let count = (!none).then(|| if estus { hero.estus.charges } else { world.inventory.count(ItemKind::Goods, quick) }.to_string());
        let name = if none { String::new() } else { world.names.name(ItemKind::Goods, quick) };
        let magic = spell.as_ref().map(|s| (s.1.to_string(), s.2.as_str(), s.3));
        if drb_quick_slots(l, [spell_icon, hand(equip::LEFT), hand(equip::RIGHT), item], magic, count, &name, w, h) {
            return;
        }
    }
    slot(cx, cy - size, spell_icon);
    slot(cx - size, cy, hand(equip::LEFT));
    slot(cx + size, cy, hand(equip::RIGHT));
    let quick = world.quick_item();
    let estus = quick == equip::ESTUS;
    if quick < 0 || estus && hero.estus.max == 0 {
        slot(cx, cy + size, None);
        l.below.extend(below);
        l.icons.extend(quads);
        return;
    }
    // The empty flask (goods 200) once the charges are gone.
    let shown = if estus && hero.estus.charges == 0 { 200 } else { quick };
    let r = slot(cx, cy + size, icon_id(&world.params, ItemKind::Goods, shown, false));
    l.below.extend(below);
    l.icons.extend(quads);
    let mut text = |s: &str, x: f32, y: f32| {
        l.text(s, x + px, y + px, px, [0.0, 0.0, 0.0, 0.9]);
        l.text(s, x, y, px, white);
    };
    let n = if estus { hero.estus.charges } else { world.inventory.count(ItemKind::Goods, quick) }.to_string();
    text(&n, r[2] - tw(&n, px) - 2.0 * b, r[3] - opends::font::HEIGHT * px - 2.0 * b);
    let name = clip_w(&world.names.name(ItemKind::Goods, quick), ui.w * 0.4, px);
    let nw = tw(&name, px);
    text(&name, ui.keep_in(cx - nw / 2.0, nw), r[3] + b + 3.0 * px);
}

/// Brightness of the humanity digits while hollow.
const HOLLOW_DIGITS: f32 = 0.33;

/// DS1's HP and stamina bars and humanity counter, from menu.drb (F20-00, F20-02), and the
/// YOU DIED banner (F23_YouDied).
fn drb_bars(l: &mut Layers, world: &World, w: u32, h: u32) {
    use opends::drb::Shape;
    let v = hud_layout();
    let Some((_, hero)) = &world.hero else { return };
    if v.is_empty() {
        return;
    }
    let xf = Xf::new(w, h, Anchor::Top);
    for p in ["bar_BG_0", "bar_BG_1", "bar_start", "bar_start1"] {
        l.drb_at(v, p, &xf, 1.0);
    }
    // A bar `len` layout pixels long (the frame's tick marks are cut, not stretched), filled to
    // `frac`.
    let bar = |l: &mut Layers, k: &str, len: f32, frac: f32| {
        let (Some(plate), Some(fill), Some(frame), Some(end)) = (el(v, &format!("plate_{k}")), el(v, &format!("bar_1_{k}")), el(v, &format!("bar_2_{k}")), el(v, &format!("{}_endbar", k.to_uppercase()))) else { return };
        let x0 = plate.rect[0];
        l.drb(plate, xf.rect([x0, plate.rect[1], x0 + len, plate.rect[3]]), 1.0);
        l.drb(fill, xf.rect([x0, fill.rect[1], x0 + len * frac.clamp(0.0, 1.0), fill.rect[3]]), 1.0);
        if let Shape::Sprite { uv, tex: Some(t), color, .. } = frame.shape {
            let width = x0 + len - frame.rect[0];
            l.sprites.push((*t, xf.rect([frame.rect[0], frame.rect[1], frame.rect[0] + width, frame.rect[3]]), [uv[0], uv[1], uv[0] + width, uv[3]], *color, false, 0));
        }
        let dx = x0 + len - end.rect[0];
        l.drb(end, xf.rect([end.rect[0] + dx, end.rect[1], end.rect[2] + dx, end.rect[3]]), 1.0);
    };
    // Lengths grow with the maximum, measured on a PTDE recording: 1201 HP is
    // 463 layout pixels (1900 HP fills the 732 px frame), 145 stamina is 265.
    bar(l, "hp", (hero.max_hp * 732.0 / 1900.0).clamp(40.0, 732.0), hero.hp / hero.max_hp.max(1.0));
    bar(l, "sp", (hero.max_stamina * 265.0 / 145.0).clamp(40.0, 732.0), hero.stamina / hero.max_stamina.max(1.0));
    // Humanity: the silver ring and always two digits ("00"), as in DS1.
    l.drb_at(v, "ring_BG", &xf, 1.0);
    // The white ring shows as a soft grey disc edge in DS1: about 40% opaque.
    l.drb_at(v, "icon_ring_0", &xf, 0.4);
    // Hollow, the digits are dark grey (brightest 84/255 on the reference recording of a new Knight);
    // human, white.
    let n = world.progress.humanity.clamp(0, 99) as usize;
    let tone = if world.progress.human { 1.0 } else { HOLLOW_DIGITS };
    for name in [format!("humanNum_1{}", n / 10), format!("humanNum_0{}", n % 10)] {
        let before = l.sprites.len();
        l.drb_at(v, &name, &xf, 1.0);
        for s in &mut l.sprites[before..] {
            s.3 = [s.3[0] * tone, s.3[1] * tone, s.3[2] * tone, s.3[3]];
        }
    }
    drb_status_gauges(l, hero, w, h);
    if hero.dead() {
        let a = (hero.dead_time / 1.5).min(1.0);
        drb_banner(l, "F23_YouDied", a, w, h);
    }
}

/// Length of a status gauge (layout pixels from the plate's left edge), where the layout's own
/// plate is 208: 62..68 on part 3 at 1:32:49, 5:01:30 and 5:26:44 (Blighttown's swamp, a level
/// 43 character), the same early and late, so not grown with the resistance as the HP bar is
/// with max HP.
const STATUS_GAUGE_LEN: f32 = 64.0;

/// DS1's status build-up gauges (menu.drb `F20_state_abnormal_bar_0..3`, left of the hero at
/// mid height): the status's icon (the status screen's resistance icons, `C01_data_simle_bg1`
/// `icon_10..13`: bleed, poison, toxic, curse), the build-up in purple (`bar_1_ab`) and,
/// once afflicted, the effect's time left in yellow over it (`bar_0_ab`), as part 3 shows it
/// at 5:26:44..5:28:45 (poisoned at 5:26:46; 0.52 left 84 s later of 180).
fn drb_status_gauges(l: &mut Layers, hero: &opends::actor::Hero, w: u32, h: u32) {
    use opends::drb::Shape;
    use opends::speffect::Status;
    let v = hud_layout();
    let icons = drb_dialog("C01_data_simle_bg1");
    let xf = Xf::new(w, h, Anchor::Middle);
    let fill = hero.effects.fill();
    let mut slot = 0;
    for st in opends::speffect::STATUSES {
        let left = hero.effects.status_left(st);
        let built = fill[st as usize];
        if built <= 0.0 && left.is_none() {
            continue;
        }
        let p = |name: &str| el(v, &format!("F20_state_abnormal_bar_{slot}/{name}"));
        let (Some(icon), Some(plate), Some(time), Some(gauge), Some(frame), Some(start), Some(end)) = (p("icon"), p("plate_ab"), p("bar_0_ab"), p("bar_1_ab"), p("bar_memori"), p("ab_startbar"), p("ab_endbar")) else { break };
        let icon_name = match st {
            Status::Bleed => "icon_10",
            Status::Poison => "icon_11",
            Status::Toxic => "icon_12",
            Status::Curse => "icon_13",
        };
        if let Some(i) = el(icons, icon_name) {
            l.drb(i, xf.rect(icon.rect), 1.0);
        }
        let (x0, len) = (plate.rect[0], STATUS_GAUGE_LEN);
        let bar = |l: &mut Layers, e: &opends::drb::Placed, frac: f32| {
            if frac > 0.0 {
                l.drb(e, xf.rect([x0, e.rect[1], x0 + len * frac.min(1.0), e.rect[3]]), 1.0);
            }
        };
        bar(l, plate, 1.0);
        bar(l, gauge, if left.is_some() { 1.0 } else { built });
        bar(l, time, left.unwrap_or(0.0));
        // The frame's tick marks are cut, not stretched (as the HP bar's).
        if let Shape::Sprite { uv, tex: Some(t), color, .. } = frame.shape {
            let width = x0 + len - frame.rect[0] + 2.0;
            l.sprites.push((*t, xf.rect([frame.rect[0], frame.rect[1], frame.rect[0] + width, frame.rect[3]]), [uv[0], uv[1], uv[0] + width, uv[3]], *color, false, 0));
        }
        l.drb(start, xf.rect(start.rect), 1.0);
        let dx = x0 + len - end.rect[0] + 1.0;
        l.drb(end, xf.rect([end.rect[0] + dx, end.rect[1], end.rect[2] + dx, end.rect[3]]), 1.0);
        slot += 1;
    }
}

/// A full-screen banner dialog (F23_*: YOU DIED, BONFIRE LIT, ...) at opacity `a`. False when
/// the layout has no such dialog.
fn drb_banner(l: &mut Layers, name: &str, a: f32, w: u32, h: u32) -> bool {
    let v = drb_dialog(name);
    let xf = Xf::new(w, h, Anchor::Middle);
    for p in v {
        l.drb(p, xf.rect(p.rect), a);
    }
    !v.is_empty()
}

/// The area-name banner (menu.drb F23_MapName, as F23 places it: the name at y 306-386 over a
/// thin white line) for place name `id` (1810 -> its sprite `mapname_18_01_0`) at opacity
/// `a`. False when the layout has no sprite for it.
fn drb_place_banner(l: &mut Layers, id: i32, a: f32, w: u32, h: u32) -> bool {
    let v = drb_dialog("F23");
    let name = format!("F23_MapName/mapname_{:02}_{:02}_{}", id / 100, id / 10 % 10, id % 10);
    let Some(p) = el(v, &name) else { return false };
    let xf = Xf::new(w, h, Anchor::Middle);
    if let Some(line) = el(v, "F23_MapName/line_white") {
        l.drb(line, xf.rect(line.rect), a);
    }
    l.drb(p, xf.rect(p.rect), a);
    true
}

/// menu.drb's banner dialog for an EMEVD banner kind.
fn banner_dialog(kind: i64) -> Option<&'static str> {
    Some(match kind {
        1 => "F23_DemonDestroy",
        2 => "F23_YouDied",
        3 => "F23_YouRevived",
        5 => "F23_TargetDestroyed",
        13 => "F23_Bonfire",
        14 => "F23_GetHumanity",
        _ => return None,
    })
}

/// The quick-slot cross from menu.drb (F20-00): the frames, the hands' and the quick item's
/// icons, the item count on its tab and the item name. False without the layout.
/// Brightness of a spell's icon while no hand holds its catalyst.
const SPELL_UNUSABLE: f32 = 0.3;

/// `magic`: the spell slot's casts left, name, and whether it can be cast now.
fn drb_quick_slots(l: &mut Layers, icons: [Option<i64>; 4], magic: Option<(String, &str, bool)>, count: Option<String>, name: &str, w: u32, h: u32) -> bool {
    let v = hud_layout();
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Bottom);
    for p in ["F20-00_magic/FE_frame", "F20-00_magic/FE_lineframe_magic", "F20-00_magic/FE_lineframe_l", "F20-00_magic/FE_lineframe_r", "F20-00_item/FE_lineframe_item"] {
        l.drb_at(v, p, &xf, 1.0);
    }
    let usable = magic.as_ref().is_none_or(|m| m.2);
    for (k, (path, icon)) in ["F20-00_magic/icon", "F20-00_arms_l/icon", "F20-00_arms_ｒ/icon", "F20-00_item/icon"].into_iter().zip(icons).enumerate() {
        // Icons stand on a round pedestal (icon_plate_0), as in DS1; a spell without its
        // catalyst is dimmed, pedestal and all.
        let dim = if k == 0 && !usable { SPELL_UNUSABLE } else { 1.0 };
        if icon.is_some() {
            l.drb_at(v, &path.replace("/icon", "/icon_plate_0"), &xf, dim);
        }
        if let (Some(i), Some(p)) = (icon, el(v, path)) {
            let c = [dim, dim, dim, 1.0];
            l.icons.push((i, xf.rect(p.rect), c));
        }
    }
    if let Some((n, spell, _)) = &magic {
        if let Some(t) = el(v, "F20-00_magic/text") {
            l.drb_at(v, "F20-00_magic/FE_key_black/icon_number_BG", &xf, 1.0);
            l.drb_at(v, "F20-00_magic/FE_key_black/icon_number_line", &xf, 1.0);
            l.drb_text(t, &xf, [0.0; 2], n);
        }
        if let Some(t) = el(v, "text_magic_name").filter(|_| !spell.is_empty()) {
            let r = xf.rect(t.rect);
            l.text_box(spell, [r[0], r[1], xf.w, r[3]], xf.px() * 0.82, 0, [1.0; 4]);
        }
    }
    if let (Some(n), Some(t)) = (count, el(v, "F20-00_item/text")) {
        l.drb_at(v, "F20-00_item/FE_key_black/icon_number_BG", &xf, 1.0);
        l.drb_at(v, "F20-00_item/FE_key_black/icon_number_line", &xf, 1.0);
        l.drb_text(t, &xf, [0.0; 2], &n);
    }
    if let Some(t) = el(v, "text_item_name").filter(|_| !name.is_empty()) {
        let r = xf.rect(t.rect);
        // 0.82: the name's height measured on PTDE screenshots.
        l.text_box(name, [r[0], r[1], xf.w, r[3]], xf.px() * 0.82, 0, [1.0; 4]);
    }
    true
}

/// The souls counter (menu.drb `soul_param`), bottom right. False without the layout.
fn drb_souls(l: &mut Layers, souls: i64, w: u32, h: u32) -> bool {
    let v = hud_layout();
    let Some(t) = el(v, "soul_param/text_param_soul") else { return false };
    let xf = Xf::new(w, h, Anchor::Bottom);
    l.drb_at(v, "soul_param/bg_parchment_0", &xf, 1.0);
    l.drb_at(v, "soul_param/Option_line_0", &xf, 1.0);
    l.text_box(&souls.to_string(), xf.rect(t.rect), xf.px() * 0.9, 2, MENU_TEXT);
    true
}

/// Boss bar `i` (menu.drb F20_boss_HP0/1): frame, fill and name. False without the layout.
fn drb_boss_bar(l: &mut Layers, i: usize, name: &str, frac: f32, w: u32, h: u32) -> bool {
    let v = hud_layout();
    let k = format!("F20_boss_HP{}", i.min(1));
    let (Some(fill), Some(t)) = (el(v, &format!("{k}/HP_bar1")), el(v, &format!("{k}/text_boss_name"))) else { return false };
    let xf = Xf::new(w, h, Anchor::Bottom);
    l.drb_at(v, &format!("{k}/ＢＧ"), &xf, 1.0);
    let r = fill.rect;
    l.drb(fill, xf.rect([r[0], r[1], r[0] + (r[2] - r[0]) * frac.clamp(0.0, 1.0), r[3]]), 1.0);
    for p in ["frame01", "frame02", "boss_bar_memori4"] {
        l.drb_at(v, &format!("{k}/{p}"), &xf, 1.0);
    }
    l.text_box(name, xf.rect(t.rect), xf.px(), 0, [1.0; 4]);
    true
}

fn hud_bar(v: &mut Vec<([f32; 4], [f32; 4])>, x: f32, y: f32, len: f32, height: f32, frac: f32, col: [f32; 4]) {
    v.push(([x - 1.0, y - 1.0, x + len + 1.0, y + height + 1.0], [0.0, 0.0, 0.0, 0.6]));
    v.push(([x, y, x + len * frac.clamp(0.0, 1.0), y + height], col));
}

/// Camera for HUD elements placed in the world: view-projection, eye and a line-of-sight test.
struct HudCam<'a> {
    mvp: opends::math::Mat4,
    eye: [f32; 3],
    collider: &'a Collider,
}

impl HudCam<'_> {
    fn new(eye: [f32; 3], dir: [f32; 3], fovy: f32, w: u32, h: u32, far: f32, collider: &Collider) -> HudCam<'_> {
        HudCam { mvp: mul(&projection(fovy, w as f32 / h.max(1) as f32, 0.1, far), &look_dir(eye, dir)), eye, collider }
    }

    fn blocked(&self, from: [f32; 3], dir: [f32; 3], dist: f32) -> bool {
        self.collider.raycast(from, dir, dist).is_some()
    }
}

/// Map and boss music level (the music bus has its own volume on top).
const MUSIC_GAIN: f32 = 0.8;
/// The characters' sounds (steps, swings, voices, blows) under their FMOD events' own volume
/// and distance. Measured against a recording of the original (the Asylum courtyard walk,
/// 11 s, 10 ms RMS): a step stands 2.1x over the ambience bed there and 0.059 high; without
/// this gain ours stand 6.1x and 0.108. This brings the steps to the original's level.
const CHARACTER_SOUND_GAIN: f32 = 0.55;
/// NPCs' spoken lines under their voice events' own volume and distance (Oscar's 0.58, most
/// 1.0; full within 2.1 m, silent past 27 m).
const VOICE_GAIN: f32 = 1.0;
/// Seconds between a voiced line's end and the next line.
const LINE_GAP: f32 = 0.3;
/// Area ambience beds (wind, the Asylum's hall), under the music.
const AMBIENCE_GAIN: f32 = 0.6;
/// A sound's gain `dist` m away: its event's own volume and 3D distances when its FEV has them
/// (the Asylum cell's flies are 0.198 and stop at 14 m, the hollows' steps 0.2-0.46), else
/// `level` fading out over `range` m.
fn sound_gain(props: Option<opends::fev::EventProps>, dist: f32, level: f32, range: f32) -> f32 {
    match props {
        Some(p) => p.gain(dist),
        None => {
            let fall = (1.0 - dist / range).clamp(0.0, 1.0);
            level * fall * fall
        }
    }
}

/// Point ambience (a fire, frogs) fades out over this distance (m); at most this many play.
const EMITTER_RANGE: f32 = 15.0;
const MAX_EMITTERS: usize = 6;

/// HUD rectangles: hero HP (red) and stamina (green) top-left, small HP bars over engaged
/// enemies' heads, red fade on death.
fn hud_rects(world: &World, w: u32, h: u32, cam: &HudCam) -> Vec<([f32; 4], [f32; 4])> {
    let mut v = Vec::new();
    let Some((_, hero)) = &world.hero else { return v };
    let ui = opends::ui::Layout::new(w, h);
    let (s, wf, hf) = (ui.s, ui.w, ui.h);
    // The bars stay visible over menus (the world does not pause): menus start below them.
    let original = !hud_layout().is_empty();
    if !original {
        let hp_len = (hero.max_hp / 3.0).clamp(80.0, 260.0) * s;
        hud_bar(&mut v, 16.0 * s, 16.0 * s, hp_len, 7.0 * s, hero.hp / hero.max_hp.max(1.0), [0.75, 0.1, 0.08, 0.95]);
        hud_bar(&mut v, 16.0 * s, 28.0 * s, hero.max_stamina * s, 5.0 * s, hero.stamina / hero.max_stamina.max(1.0), [0.2, 0.6, 0.2, 0.95]);
    }
    // Status buildup gauges (poison, toxic, bleed, curse) below the stamina bar; full and
    // pulsing while the status is in effect. (DS1's own, from the layout: [`drb_status_gauges`].)
    let fill = if original { [0.0; 4] } else { hero.effects.fill() };
    let mut y = 38.0 * s;
    for st in opends::speffect::STATUSES.into_iter().filter(|_| !original) {
        let k = st as usize;
        let on = hero.effects.afflicted(st);
        if fill[k] <= 0.0 && !on {
            continue;
        }
        let col = [[0.55, 0.75, 0.2, 0.95], [0.6, 0.3, 0.75, 0.95], [0.85, 0.15, 0.15, 0.95], [0.65, 0.65, 0.65, 0.95]][k];
        let col = if on { [col[0], col[1], col[2], 0.6 + 0.35 * (hero.anim.time * 6.0).sin().abs()] } else { col };
        hud_bar(&mut v, 16.0 * s, y, 60.0 * s, 3.0 * s, if on { 1.0 } else { fill[k] }, col);
        y += 6.0 * s;
    }
    // Small bars over hurt / fighting enemies' heads (hidden off screen and behind walls).
    for (head, frac) in world.enemy_bars() {
        let Some(ndc) = opends::math::project(&cam.mvp, head).filter(|q| q[0].abs() <= 1.0 && q[1].abs() <= 1.0) else { continue };
        let d = [head[0] - cam.eye[0], head[1] - cam.eye[1], head[2] - cam.eye[2]];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if dist > 0.5 && cam.blocked(cam.eye, [d[0] / dist, d[1] / dist, d[2] / dist], dist - 0.4) {
            continue;
        }
        let (len, th) = (44.0 * s, 3.0 * s);
        let (x, y) = ((ndc[0] * 0.5 + 0.5) * wf, (0.5 - ndc[1] * 0.5) * hf);
        hud_bar(&mut v, x - len / 2.0, y - th, len, th, frac, [0.7, 0.1, 0.08, 0.95]);
    }
    if hero.dead() && !original {
        let a = (hero.dead_time / 1.5).min(1.0);
        v.push(([0.0, 0.0, wf, hf], [0.25, 0.0, 0.0, 0.45 * a]));
        v.push(([0.0, hf * 0.44, wf, hf * 0.56], [0.0, 0.0, 0.0, 0.7 * a]));
        v.push(([wf * 0.3, hf * 0.497, wf * 0.7, hf * 0.503], [0.6, 0.05, 0.05, a]));
    }
    v
}

/// A glyph of the game's fonts: texture page, rect, texture coordinates, colour.
type HudGlyph = (usize, [f32; 4], [f32; 4], [f32; 4]);

/// A menu.drb sprite: TEXI index (`usize::MAX`: untextured), rect, texel rect, colour, additive,
/// orientation ([`opends::drb::Shape::Sprite`]).
type HudSprite = (usize, [f32; 4], [f32; 4], [f32; 4], bool, u8);

/// The game's menu and HUD layout (menu.drb), set by [`HudIcons::new`]; unset, the HUD and
/// banners are the built-in ones.
/// God mode for testing (`--god`, F1): kept across deaths, respawns and map changes.
static GOD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The last dev key's note (F2-F6) and when it was set. It shows under the god-mode line for
/// [`DEV_NOTE_SECS`].
static DEV_NOTE: std::sync::Mutex<Option<(String, Instant)>> = std::sync::Mutex::new(None);
const DEV_NOTE_SECS: f32 = 3.0;

/// Dev mode's fast travel destinations (F5, `dest=` in shots), read on first use.
static TRAVEL_SPOTS: std::sync::OnceLock<Vec<opends::travel::BonfireSpot>> = std::sync::OnceLock::new();

fn travel_spots(vfs: &Vfs) -> &'static [opends::travel::BonfireSpot] {
    TRAVEL_SPOTS.get_or_init(|| opends::travel::all(vfs))
}

/// Opens (or closes) the fast travel list on the bonfire nearest the hero in this map.
fn toggle_travel_menu(world: &mut World, vfs: &Vfs) {
    if world.travel_menu.take().is_some() {
        return;
    }
    let spots = travel_spots(vfs);
    let here = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
    let d2 = |p: [f32; 3]| (0..3).map(|k| (p[k] - here[k]).powi(2)).sum::<f32>();
    let near = spots.iter().enumerate().filter(|(_, b)| b.map == world.map).min_by(|a, b| d2(a.1.pos).total_cmp(&d2(b.1.pos))).map_or(0, |(k, _)| k);
    world.travel_menu = Some(near);
}

/// Dev key F6 (the harness word `maxlevel`): every attribute at 99 and the soul level with
/// them (713 at most, a Sorcerer's), at full HP and stamina.
fn max_level(world: &mut World) {
    world.progress.max_out();
    world.apply_progress();
    if let Some((_, h)) = &mut world.hero {
        (h.hp, h.stamina) = (h.max_hp, h.max_stamina);
    }
    dev_note(format!("Every attribute 99: soul level {} (F6)", world.progress.level));
}

/// Shows `s` on screen for a moment (and in the log).
fn dev_note(s: String) {
    eprintln!("dev: {s}");
    *DEV_NOTE.lock().unwrap_or_else(|e| e.into_inner()) = Some((s, Instant::now()));
}

/// The testing kit (F4, `--giveall`, the harness word `giveall`): every weapon, armour piece,
/// ring, consumable, material and spell in the inventory ([`opends::inventory::every_item`]),
/// with a note on screen. `quiet`: no note when nothing was new (each new map's
/// start under `--giveall`).
fn give_all(world: &mut World, quiet: bool) {
    let n = world.give_every_item();
    if n > 0 || !quiet {
        dev_note(format!("Every item in the inventory: {n} new (F4)"));
    }
}
// Key guides and messages show the pad's buttons (DS1's icons) after pad input, the keys after
// keyboard input.
use opends::talk::PAD_GLYPHS;

/// A key-guide button: its icon in the menu font (dsfont24's page `DSFont24_1000`, which DS1's
/// FMG tags such as `<?conclusion?>` stand for) and its key on the keyboard.
#[derive(Clone, Copy)]
enum Btn {
    /// D-pad, all four ways / up-down / left-right.
    Dpad,
    DpadUD,
    DpadLR,
    A,
    B,
    X,
    Y,
}

impl Btn {
    fn glyph(self) -> &'static str {
        match self {
            Btn::Dpad => "\u{2464}",
            Btn::DpadUD => "\u{246e}",
            Btn::DpadLR => "\u{246d}",
            Btn::A => "\u{2463}",
            Btn::B => "\u{2462}",
            Btn::X => "\u{2461}",
            Btn::Y => "\u{2460}",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Btn::Dpad => "Arrows",
            Btn::DpadUD => "Up/Down",
            Btn::DpadLR => "Left/Right",
            Btn::A => "Enter",
            Btn::B => "Backspace",
            Btn::X => "Delete",
            Btn::Y => "Insert",
        }
    }
}

/// A key guide as DS1 writes it (FMG 22010 and the like: `<?conclusion?>:Enter`), with the
/// pad's icons or this port's keys.
/// The action button in prompts ("A: Open"): the pad's A, or Q (DS1's PC action key).
fn action_key() -> &'static str {
    if PAD_GLYPHS.load(std::sync::atomic::Ordering::Relaxed) { Btn::A.glyph() } else { "Q" }
}

/// The action button's guide in the world ("(A):Read message", "Q: Pick up"): the item box
/// closes with it too.
fn action_guide(s: &str) -> String {
    if PAD_GLYPHS.load(std::sync::atomic::Ordering::Relaxed) { format!("{}:{s}", Btn::A.glyph()) } else { format!("{}: {s}", action_key()) }
}

fn guide(items: &[(Btn, &str)]) -> String {
    let pad = PAD_GLYPHS.load(std::sync::atomic::Ordering::Relaxed);
    let parts: Vec<String> = items.iter().map(|&(b, s)| if pad { format!("{}:{s}", b.glyph()) } else { format!("{}: {s}", b.key()) }).collect();
    parts.join(if pad { " " } else { "   " })
}

static MENU_DRB: std::sync::OnceLock<opends::drb::Drb> = std::sync::OnceLock::new();

/// Where a menu.drb layout (1280x720) sits on a screen of another shape: uniform scale, centred
/// across, and held to the top, the middle or the bottom.
#[derive(Clone, Copy, Debug)]
struct Xf {
    s: f32,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Anchor {
    Top,
    Middle,
    Bottom,
}

impl Xf {
    fn new(w: u32, h: u32, a: Anchor) -> Xf {
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let s = (w / 1280.0).min(h / 720.0);
        let y0 = match a {
            Anchor::Top => 0.0,
            Anchor::Middle => (h - 720.0 * s) / 2.0,
            Anchor::Bottom => h - 720.0 * s,
        };
        Xf { s, x0: (w - 1280.0 * s) / 2.0, y0, w, h }
    }

    /// A layout rect on screen; rects spanning the whole layout width or height span the screen.
    fn rect(&self, r: [f32; 4]) -> [f32; 4] {
        let mut q = [self.x0 + r[0] * self.s, self.y0 + r[1] * self.s, self.x0 + r[2] * self.s, self.y0 + r[3] * self.s];
        if r[0] <= 0.0 && r[2] >= 1280.0 {
            (q[0], q[2]) = (0.0, self.w);
        }
        if r[1] <= 0.0 && r[3] >= 720.0 {
            (q[1], q[3]) = (0.0, self.h);
        }
        q
    }

    /// The layout's font pixel: its text is DSFont24 at 720p size.
    fn px(&self) -> f32 {
        3.0 * self.s
    }
}

/// The elements of menu.drb dialog `name`, flattened once.
fn drb_dialog(name: &str) -> &'static [opends::drb::Placed<'static>] {
    type Cache = std::sync::Mutex<HashMap<String, &'static [opends::drb::Placed<'static>]>>;
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    let Some(d) = MENU_DRB.get() else { return &[] };
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    c.entry(name.to_string()).or_insert_with(|| Box::leak(d.find(name).map(|i| d.flatten(i, [0.0, 0.0])).unwrap_or_default().into_boxed_slice()))
}

/// HUD dialogs F20-00 (bars, quick slots, souls, boss bars) and F20-02 (humanity), flattened once.
fn hud_layout() -> &'static [opends::drb::Placed<'static>] {
    static L: std::sync::OnceLock<Vec<opends::drb::Placed<'static>>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut v = drb_dialog("F20-00").to_vec();
        v.extend_from_slice(drb_dialog("F20-02"));
        v
    })
}

fn el<'a>(v: &'a [opends::drb::Placed<'static>], path: &str) -> Option<&'a opends::drb::Placed<'static>> {
    v.iter().find(|p| p.path == path)
}

/// The game's fonts (glyph tables), set once [`HudIcons::new`] has loaded them; unset, text
/// uses the built-in bitmap font.
static UI_FONTS: std::sync::OnceLock<UiFonts> = std::sync::OnceLock::new();

struct UiFonts {
    /// By [`Face`].
    faces: [opends::ccm::Ccm; 2],
    /// Each face's first page in [`HudIcons`]' font textures.
    offset: [usize; 2],
}

/// DS1 writes menus and the HUD in DSFont24 and subtitles in TalkFont24.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Face {
    Menu = 0,
    Talk = 1,
}

/// The menu font's page of button icons (`DSFont24_1000`, after pages 0000 and 0001).
const ICON_PAGE: usize = 2;

fn face(f: Face) -> Option<(&'static opends::ccm::Ccm, usize)> {
    UI_FONTS.get().map(|u| (&u.faces[f as usize], u.offset[f as usize]))
}

/// Scale of the game fonts for a layout's font pixel `px`: their glyphs are sized for 720p,
/// where `px` is 3.
fn glyph_scale(px: f32) -> f32 {
    px / 3.0
}

/// Width of `s` in pixels.
fn tw(s: &str, px: f32) -> f32 {
    tw_in(Face::Menu, s, px)
}

fn tw_in(f: Face, s: &str, px: f32) -> f32 {
    match face(f) {
        Some((c, _)) => c.measure(s, glyph_scale(px)).ceil(),
        None => s.chars().count() as f32 * opends::font::ADVANCE * px,
    }
}

/// `s` cut to `max_w` pixels, ending with "..".
fn clip_w(s: &str, max_w: f32, px: f32) -> String {
    match face(Face::Menu) {
        Some((c, _)) => c.clip(s, max_w, glyph_scale(px)),
        None => opends::ui::clip(s, (max_w / (opends::font::ADVANCE * px)).floor().max(1.0) as usize),
    }
}

/// `s` word-wrapped to `max_w` pixels.
fn wrap_w(f: Face, s: &str, max_w: f32, px: f32) -> Vec<String> {
    match face(f) {
        Some((c, _)) => c.wrap(s, max_w, glyph_scale(px)),
        None => opends::font::wrap(s, ((max_w / (opends::font::ADVANCE * px)) as usize).max(1)),
    }
}

/// Text width available inside `r`, a panel of `f`.
fn inner_w(f: &opends::ui::MenuFrame, r: [f32; 4]) -> f32 {
    r[2] - r[0] - 2.0 * (f.border + f.pad)
}

/// HUD drawing in layers: boxes, then item icons over them, then more boxes, then text over
/// all of them.
#[derive(Default)]
struct Layers {
    below: Vec<HudRect>,
    icons: Vec<HudIcon>,
    above: Vec<HudRect>,
    glyphs: Vec<HudGlyph>,
    sprites: Vec<HudSprite>,
    /// Drawn after all of these (a question over a screen's text).
    over: Option<Box<Layers>>,
}

impl Layers {
    /// Draws a menu.drb element: sprites, flat rects and gradients (`rect`: its screen rect,
    /// `alpha` multiplies its colour). Other shapes draw nothing.
    fn drb(&mut self, p: &opends::drb::Placed, rect: [f32; 4], alpha: f32) {
        use opends::drb::Shape;
        let fade = |c: [f32; 4]| [c[0], c[1], c[2], c[3] * alpha];
        match p.shape {
            Shape::Sprite { uv, tex: Some(t), additive, orient, color } => self.sprites.push((*t, rect, *uv, fade(*color), *additive, *orient)),
            Shape::MonoRect { color } => self.sprites.push((usize::MAX, rect, [0.0; 4], fade(*color), false, 0)),
            Shape::Gradient { colors } => {
                // Vertical gradient (the banners' edges, the subtitles' shade) in strips about
                // 3 px tall, so no band shows.
                let n = ((rect[3] - rect[1]).abs() / 3.0).ceil().clamp(8.0, 240.0) as usize;
                for k in 0..n {
                    let t = (k as f32 + 0.5) / n as f32;
                    let c: [f32; 4] = std::array::from_fn(|i| colors[0][i] + (colors[2][i] - colors[0][i]) * t);
                    let (y0, y1) = (rect[1] + (rect[3] - rect[1]) * k as f32 / n as f32, rect[1] + (rect[3] - rect[1]) * (k + 1) as f32 / n as f32);
                    self.sprites.push((usize::MAX, [rect[0], y0, rect[2], y1], [0.0; 4], fade(c), false, 0));
                }
            }
            _ => {}
        }
    }

    /// Draws menu.drb dialog `name` stretched so that its sprites' bounds fill `target` (for
    /// menus laid out differently from DS1's). False without the layout.
    fn drb_fit(&mut self, name: &str, target: [f32; 4], alpha: f32) -> bool {
        let v = drb_dialog(name);
        let b = v.iter().filter(|p| matches!(p.shape, opends::drb::Shape::Sprite { tex: Some(_), .. })).map(|p| p.rect).reduce(|a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]);
        let Some(b) = b.filter(|b| b[2] > b[0] && b[3] > b[1]) else { return false };
        let (sx, sy) = ((target[2] - target[0]) / (b[2] - b[0]), (target[3] - target[1]) / (b[3] - b[1]));
        for p in v {
            let r = p.rect;
            self.drb(p, [target[0] + (r[0] - b[0]) * sx, target[1] + (r[1] - b[1]) * sy, target[0] + (r[2] - b[0]) * sx, target[1] + (r[3] - b[1]) * sy], alpha);
        }
        true
    }

    /// Draws HUD element `path` where the layout puts it.
    fn drb_at(&mut self, v: &[opends::drb::Placed<'static>], path: &str, xf: &Xf, alpha: f32) -> Option<[f32; 4]> {
        let p = el(v, path)?;
        let r = xf.rect(p.rect);
        self.drb(p, r, alpha);
        Some(r)
    }

    /// `s` in screen rect `r` at font pixel `px`: left (0), centred (1) or right (2), centred
    /// vertically.
    fn text_box(&mut self, s: &str, r: [f32; 4], px: f32, h_align: u8, col: [f32; 4]) {
        let s = clip_w(s, r[2] - r[0], px);
        let w = tw(&s, px);
        let x = match h_align {
            0 => r[0],
            1 => (r[0] + r[2] - w) / 2.0,
            _ => r[2] - w,
        };
        self.text(&s, x.round(), ((r[1] + r[3]) / 2.0 - opends::font::HEIGHT * px / 2.0).round(), px, col);
    }

    /// `s` in the menu font with its top-left at (`x`, `y`): a line `HEIGHT * px` high, as the
    /// bitmap font's.
    fn text(&mut self, s: &str, x: f32, y: f32, px: f32, col: [f32; 4]) {
        self.text_in(Face::Menu, s, x, y, px, col);
    }

    fn text_in(&mut self, f: Face, s: &str, x: f32, y: f32, px: f32, col: [f32; 4]) {
        match face(f) {
            Some((c, page0)) => {
                let k = glyph_scale(px);
                // Centred on the bitmap font's line, so layouts keep their spacing.
                let y = y + (opends::font::HEIGHT * px - c.cell() * k) / 2.0;
                // The button icons' page is in colour: drawn as is, only faded with the text.
                let icons = matches!(f, Face::Menu).then_some(ICON_PAGE);
                self.glyphs.extend(c.layout(s, x, y, k).into_iter().map(|q| (page0 + q.page, q.rect, q.uv, if Some(q.page) == icons { [1.0, 1.0, 1.0, col[3]] } else { col })));
            }
            None => self.above.extend(opends::font::rects(s, x, y, px).into_iter().map(|r| (r, col))),
        }
    }

    /// A detail-panel line `w` wide: "name\tvalue" puts the value at the right edge.
    fn line(&mut self, s: &str, x: f32, y: f32, w: f32, px: f32, col: [f32; 4]) {
        match s.split_once('\t') {
            Some((name, value)) => {
                let vw = tw(value, px);
                self.text(&clip_w(name, w - vw - 2.0 * px, px), x, y, px, col);
                self.text(value, x + w - vw, y, px, col);
            }
            None => self.text(&clip_w(s, w, px), x, y, px, col),
        }
    }

    /// `s` on a dark box (prompts, the souls counter), drawn below the icons.
    fn boxed(&mut self, s: &str, x: f32, y: f32, px: f32, col: [f32; 4], shade: f32) {
        let width = tw(s, px);
        self.below.push(([x - 3.0 * px, y - 3.0 * px, x + width + 3.0 * px, y + opends::font::HEIGHT * px + 3.0 * px], [0.0, 0.0, 0.0, shade]));
        self.text(s, x, y, px, col);
    }

    /// A `fill`ed panel with an `edge` border `b` wide just inside `r`.
    fn panel(&mut self, r: [f32; 4], b: f32, edge: [f32; 4], fill: [f32; 4]) {
        self.below.push(([r[0] + b, r[1] + b, r[2] - b, r[3] - b], fill));
        for e in [[r[0], r[1], r[2], r[1] + b], [r[0], r[3] - b, r[2], r[3]], [r[0], r[1] + b, r[0] + b, r[3] - b], [r[2] - b, r[1] + b, r[2], r[3] - b]] {
            self.below.push((e, edge));
        }
    }
}

// DS1 menu palette: near-black panels with thin gold borders, parchment text.
const MENU_EDGE: [f32; 4] = [0.66, 0.56, 0.36, 1.0];
const MENU_EDGE_DIM: [f32; 4] = [0.38, 0.31, 0.19, 1.0];
const MENU_FILL: [f32; 4] = [0.02, 0.02, 0.025, 0.92];
const MENU_PANEL: [f32; 4] = [0.07, 0.06, 0.045, 0.9];
const MENU_SEL: [f32; 4] = [0.42, 0.32, 0.13, 0.65];
const MENU_TITLE: [f32; 4] = [0.95, 0.8, 0.35, 1.0];
const MENU_TEXT: [f32; 4] = [0.92, 0.9, 0.85, 1.0];
/// Level Up's changed figures (DS1's blue, part 1 at 12:50).
const LEVEL_CHANGED: [f32; 4] = [0.25, 0.45, 0.95, 1.0];
const MENU_DIM: [f32; 4] = [0.62, 0.6, 0.55, 1.0];
const MENU_GREY: [f32; 4] = [0.45, 0.45, 0.45, 1.0];

/// True while a full-screen menu covers the HUD.
/// F11 or Alt+Enter: switch between the window and fullscreen at the desktop's resolution.
fn fullscreen_key(k: Keycode, m: sdl2::keyboard::Mod) -> bool {
    use sdl2::keyboard::Mod;
    k == Keycode::F11 || (matches!(k, Keycode::Return | Keycode::KpEnter) && m.intersects(Mod::LALTMOD | Mod::RALTMOD))
}

fn toggle_fullscreen(window: &sdl2::video::Window) {
    use sdl2::sys::{SDL_GetWindowFlags, SDL_SetWindowFullscreen, SDL_WindowFlags};
    let full = SDL_WindowFlags::SDL_WINDOW_FULLSCREEN_DESKTOP as u32;
    // SAFETY: the window is alive for the whole call; SDL only changes its display mode.
    unsafe {
        let on = SDL_GetWindowFlags(window.raw()) & full == full;
        SDL_SetWindowFullscreen(window.raw(), if on { 0 } else { full });
    }
}

/// The HUD hides behind every menu but DS1's small Start menu box (the recording shows the
/// bars, quick slots and souls with it open).
fn hud_hidden(world: &World) -> bool {
    use opends::game::{StartMenu, StartPage};
    // The bonfire's menu leaves the HUD in view (the reference walkthrough, part 1, 12:48).
    let over_hud = world.bonfire_menu.is_some() && world.item_menu.is_none() && world.equip_menu.is_none() && world.level_menu.is_none() && world.attune_menu.is_none();
    menu_open(world) && !over_hud && !matches!(world.start_menu, Some(StartMenu { page: StartPage::Top, .. }) if !drb_dialog("R00").is_empty())
}

/// DS1's Start menu (menu.drb R00, top right): the four icons with the selected one in gold,
/// LB/RB, the selected entry's description and the key guide.
fn drb_start_menu(l: &mut Layers, sel: usize, w: u32, h: u32) -> bool {
    let v = drb_dialog("R00");
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Top);
    let guide = guide(&[(Btn::DpadLR, "Select"), (Btn::A, "Enter"), (Btn::B, "Close")]);
    let px = xf.px() * 0.85;
    // The box reaches 1165 in the recording (1122 in the layout) and fits the key guide.
    let right = el(v, "R04-03/text_help0").map_or(1165.0, |t| (t.rect[0] + tw(&guide, px) / xf.s + 16.0).max(1165.0));
    for p in v.iter().filter(|p| p.path.starts_with("BG/") || p.path.starts_with("R00-00/category_LR/")) {
        let r = p.rect;
        let r = if p.path.starts_with("BG/") { [r[0], r[1], r[2] + right - 1122.0, r[3]] } else { r };
        l.drb(p, xf.rect(r), 1.0);
    }
    for (k, icon) in ["icon_inventory", "icon_equip", "icon_status", "icon_qwc"].into_iter().enumerate() {
        let name = if k == sel { format!("R00-00/changeover_{k}") } else { format!("R00-00/{icon}") };
        l.drb_at(v, &name, &xf, 1.0);
    }
    // menu.msgbnd 10001..10004: what each entry does.
    const HELP: [&str; 4] = ["Browse and use items", "Change equipment", "View status", "Configure options or quit the game"];
    for (name, s) in [("R04-02/text_help0", HELP.get(sel).copied().unwrap_or("")), ("R04-03/text_help0", guide.as_str())] {
        if let Some(t) = el(v, name) {
            let r = t.rect;
            l.text_box(s, xf.rect([r[0], r[1], right, r[3]]), px, 0, MENU_TEXT);
        }
    }
    true
}

fn menu_open(world: &World) -> bool {
    world.item_menu.is_some() || world.shop.is_some() || world.equip_menu.is_some() || world.level_menu.is_some() || world.attune_menu.is_some() || world.bonfire_menu.is_some() || world.start_menu.is_some() || world.travel_menu.is_some()
}

/// DS1's talk list (menu.drb F04-01), shared by NPC menus and the bonfire: eleven ruled rows,
/// the cursor ink on the selected one, scroll marks and the key guide. False without the layout.
fn drb_talk_menu(l: &mut Layers, items: &[String], sel: usize, w: u32, h: u32) -> bool {
    const ROWS: usize = 11;
    let v = drb_dialog("F04");
    if el(v, "F04-01/button0_0").is_none() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Top);
    // The slider only while the list scrolls.
    let scrolls = items.len() > ROWS;
    let skip = |p: &str| ["cursor", "grayout_drop", "button", "text_key-guide"].iter().any(|k| p.starts_with(&format!("F04-01/{k}"))) || (!scrolls && p == "F04-01/scrollbar");
    // The parchment is larger than its box (R03_bg_normal) and is cut to it, as in DS1.
    let clip = el(v, "F04-01/BG/R03_bg_normal").map(|p| p.rect);
    for p in v.iter().filter(|p| p.path.starts_with("F04-01/") && !skip(&p.path)) {
        match (clip, p.shape) {
            (Some(c), opends::drb::Shape::Sprite { uv, tex: Some(t), additive, orient, color }) if p.path.starts_with("F04-01/BG/R03_bg_normal/") => {
                let r = p.rect;
                let cut = [r[0].max(c[0]), r[1].max(c[1]), r[2].min(c[2]), r[3].min(c[3])];
                let (sx, sy) = ((uv[2] - uv[0]) / (r[2] - r[0]).max(1.0), (uv[3] - uv[1]) / (r[3] - r[1]).max(1.0));
                let uv = [uv[0] + (cut[0] - r[0]) * sx, uv[1] + (cut[1] - r[1]) * sy, uv[2] - (r[2] - cut[2]) * sx, uv[3] - (r[3] - cut[3]) * sy];
                l.sprites.push((*t, xf.rect(cut), uv, *color, *additive, *orient));
            }
            _ => l.drb(p, xf.rect(p.rect), 1.0),
        }
    }
    let first = (sel + 1).saturating_sub(ROWS);
    for (k, s) in items.iter().enumerate().skip(first).take(ROWS) {
        let row = k - first;
        if k == sel {
            if let (Some(ink), Some(c)) = (el(v, "F04-01/cursor/cursor_ink_0_0"), el(v, &format!("F04-01/cursor{row}_0"))) {
                l.drb(ink, xf.rect(c.rect), 1.0);
            }
        }
        if let Some(t) = el(v, &format!("F04-01/button{row}_0")) {
            l.drb_text(t, &xf, [0.0; 2], s);
        }
    }
    if let Some(t) = el(v, "F04-01/text_key-guide") {
        let g = guide(&[(Btn::Dpad, "Select"), (Btn::A, "Enter"), (Btn::B, "Close")]);
        l.text_box(&g, xf.rect(t.rect), xf.px() * 0.85, 0, MENU_TEXT);
    }
    true
}

/// The bonfire's menu while resting (its own script's entries, `TalkSystem::bonfire_entries`).
fn bonfire_rects(l: &mut Layers, world: &World, talk: &opends::talk::TalkSystem, w: u32, h: u32) {
    let Some(sel) = world.bonfire_menu else { return };
    let items: Vec<String> = talk.bonfire_entries().into_iter().map(|e| e.1).collect();
    if !drb_talk_menu(l, &items, sel, w, h) {
        talk_rects(l, &opends::talk::Dialogue { menu: Some((items, sel)), ..Default::default() }, true, w, h);
    }
}

/// One list row: icon, label, right-aligned value (count, price, slot).
struct MenuRow {
    icon: Option<i64>,
    label: String,
    right: String,
    col: [f32; 4],
}

impl MenuRow {
    fn text(label: String) -> MenuRow {
        MenuRow { icon: None, label, right: String::new(), col: MENU_TEXT }
    }
}

/// The window, its list and detail panels, title, footer hints and (when it scrolls) the
/// list position.
fn menu_frame(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, title: &str, footer: &str, rows: usize, sel: usize) {
    // DS1's leather sheet and the detail panel's bar frame; flat panels without the layout.
    // The sheet's torn edges are transparent: it reaches a little past the window.
    let (ww, wh) = (f.window[2] - f.window[0], f.window[3] - f.window[1]);
    let sheet = [f.window[0] - 0.02 * ww, f.window[1] - 0.07 * wh, f.window[2] + 0.01 * ww, f.window[3] + 0.03 * wh];
    if l.drb_fit("parchment1", sheet, 1.0) {
        l.drb_fit("R02_status_frame_r", f.detail, 1.0);
    } else {
        l.panel(f.window, f.border, MENU_EDGE, MENU_FILL);
        l.panel(f.list, f.border, MENU_EDGE_DIM, MENU_PANEL);
        l.panel(f.detail, f.border, MENU_EDGE_DIM, MENU_PANEL);
    }
    let (width, px) = (inner_w(f, f.window), ui.px);
    l.text(&clip_w(title, width, px), f.title[0], f.title[1], px, MENU_TITLE);
    let pos = if rows > f.rows() { format!("{}/{}", sel + 1, rows) } else { String::new() };
    let pw = tw(&pos, px);
    l.text(&clip_w(footer, width - pw - ui.cw, px), f.footer[0], f.footer[1], px, MENU_DIM);
    l.text(&pos, f.window[2] - f.border - f.pad - pw, f.footer[1], px, MENU_DIM);
}

/// The visible part of `rows` with `sel` highlighted; icons fill the row height.
fn menu_list(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, rows: &[MenuRow], sel: Option<usize>) {
    use opends::{font, ui};
    let px = ui.px;
    for (k, i) in ui::Layout::scroll(rows.len(), sel.unwrap_or(0), f.rows()).enumerate() {
        let (r, row) = (f.row(k), &rows[i]);
        let on = Some(i) == sel;
        // The selected row: DS1's ink-stroke cursor.
        if on && !l.drb_fit("cursor01", r, 1.0) {
            l.below.push((r, MENU_SEL));
        }
        let mut x = r[0] + f.pad;
        if f.row_h > ui.lh {
            let ih = r[3] - r[1] - 2.0 * px;
            let iw = (ih * 82.0 / 92.0).round();
            if let Some(icon) = row.icon {
                l.icons.push((icon, [x, r[1] + px, x + iw, r[3] - px], [1.0; 4]));
            }
            x += iw + f.pad;
        }
        let ty = ((r[1] + r[3]) / 2.0 - font::HEIGHT * px / 2.0).round();
        let avail = r[2] - f.pad - x;
        let right = clip_w(&row.right, avail / 2.0, px);
        let rw = tw(&right, px);
        let label = clip_w(&row.label, avail - rw - if right.is_empty() { 0.0 } else { ui.cw }, px);
        l.text(&label, x, ty, px, if on { MENU_TITLE } else { row.col });
        l.text(&right, r[2] - f.pad - rw, ty, px, if on { MENU_TITLE } else { MENU_DIM });
    }
}

/// Lines describing an item's numbers: attack and requirements, defence, weight.
fn item_stats(world: &World, it: &opends::inventory::Item) -> Vec<String> {
    use opends::inventory::ItemKind;
    let gp = &world.params;
    let t = it.kind.table();
    let Some(row) = gp.resolve(t, it.id) else { return Vec::new() };
    let f = |k: &str| gp.float(t, row, k).unwrap_or(0.0);
    let i = |k: &str| gp.int(t, row, k).unwrap_or(0);
    match it.kind {
        ItemKind::Weapon => {
            let mut v = vec![format!("Atk {}", f("attackBasePhysics") as i64)];
            let elem: Vec<String> = [("Mag", "attackBaseMagic"), ("Fire", "attackBaseFire"), ("Ltn", "attackBaseThunder")].iter().filter(|(_, k)| f(k) > 0.0).map(|(n, k)| format!("{n} {}", f(k) as i64)).collect();
            if !elem.is_empty() {
                v.push(elem.join(" "));
            }
            v.push(format!("Str {} Dex {}", i("properStrength"), i("properAgility")));
            v.push(format!("Weight {:.1}", f("weight")));
            v
        }
        ItemKind::Protector => vec![format!("Def {}", f("defensePhysics") as i64), format!("Poise {}", f("saDurability") as i64), format!("Weight {:.1}", f("weight"))],
        ItemKind::Accessory => Vec::new(),
        ItemKind::Goods => vec![format!("Held {}", world.inventory.count(it.kind, it.id).max(it.num))],
    }
}

/// The detail panel for `it`: large icon, name, type and `extra` lines beside it, the
/// description below, stopping above `bottom`.
fn item_detail(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, world: &World, female: bool, it: Option<&opends::inventory::Item>, extra: &[String], bottom: f32) {
    let Some(it) = it else { return };
    let (px, lh) = (ui.px, ui.lh);
    let d = f.detail;
    let inset = f.border + f.pad;
    let (x0, y0, x1) = (d[0] + inset, d[1] + inset, d[2] - inset);
    // Whole-pixel scale of the 41x46 icon: px at most, and no more than 40% of the panel.
    let k = px.min(((x1 - x0) * 0.4 / 41.0).floor()).max(1.0);
    let (iw, ih) = (41.0 * k, 46.0 * k);
    if let Some(icon) = opends::icons::icon_id(&world.params, it.kind, it.id, female) {
        l.panel([x0, y0, x0 + iw + 2.0 * f.border, y0 + ih + 2.0 * f.border], f.border, MENU_EDGE_DIM, [0.0, 0.0, 0.0, 0.5]);
        l.icons.push((icon, [x0 + f.border, y0 + f.border, x0 + f.border + iw, y0 + f.border + ih], [1.0; 4]));
    }
    let tx = x0 + iw + 2.0 * f.border + f.pad;
    let side = (x1 - tx).max(px);
    let mut y = y0;
    let line = |l: &mut Layers, s: &str, col: [f32; 4], y: &mut f32| {
        l.line(s, tx, *y, side, px, col);
        *y += lh;
    };
    for s in wrap_w(Face::Menu, &world.names.name(it.kind, it.id), side, px).iter().take(2) {
        line(l, s, MENU_TITLE, &mut y);
    }
    // The type line ("Shield"), unless the description already starts with it (weapons do).
    let caption = world.names.caption(it.kind, it.id).unwrap_or("");
    if let Some(info) = world.names.info(it.kind, it.id).filter(|i| it.kind != opends::inventory::ItemKind::Goods && !caption.contains(i)) {
        line(l, info, MENU_DIM, &mut y);
    }
    for s in extra {
        line(l, s, MENU_TEXT, &mut y);
    }
    let mut y = y.max(y0 + ih + 2.0 * f.border + f.pad);
    let width = inner_w(f, d);
    if !caption.is_empty() {
        let lines = wrap_w(Face::Menu, &opends::ui::reflow(caption), width, px);
        let fit = ((bottom - y) / lh).floor().max(0.0) as usize;
        for (n, s) in lines.iter().take(fit).enumerate() {
            let s = if n + 1 == fit && lines.len() > fit { clip_w(&format!("{s}.."), width, px) } else { s.clone() };
            l.text(&s, x0, y, px, MENU_DIM);
            y += lh;
        }
    }
}

/// Lines at the bottom of the detail panel; returns the y where they start.
fn detail_footer(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, lines: &[(String, [f32; 4])]) -> f32 {
    let d = f.detail;
    let inset = f.border + f.pad;
    let top = d[3] - inset - lines.len() as f32 * ui.lh;
    for (n, (s, col)) in lines.iter().enumerate() {
        l.line(s, d[0] + inset, top + n as f32 * ui.lh, inner_w(f, d), ui.px, *col);
    }
    top - f.pad
}

/// DS1's inventory from menu.drb (dialog I01) on the 1280x720 layout:
/// - the leather sheet, its header and the eight category tabs (empty ones blacked out, the
///   selected item's tab under the tab cursor);
/// - four rows of the selected item's category, each with its icon, count, name and a second
///   line: attack, durability and weight for weapons, defence for armour, a caption for goods;
///   the selected row under the ink cursor;
/// - the selected item's details inside the frame on the right.
///
/// False without the layout.
/// A menu.drb Text element's alignment and size, from its font word: byte 2 holds the
/// alignment (bit 0 right, as counts and status values show; 0x02/0x0a taken as centred),
/// the low byte a size class. The
/// sizes are x-heights measured on PTDE screenshots against dsfont24.
fn drb_font(p: &opends::drb::Placed) -> (u8, f32) {
    let font = match p.shape {
        opends::drb::Shape::Text { font, .. } => *font,
        _ => 0,
    };
    let align = match (font >> 16) & 0xff {
        b if b & 1 == 1 => 2,
        0x02 | 0x0a => 1,
        _ => 0,
    };
    let scale = match font & 0xff {
        0..=5 => 0.82,
        6 | 7 => 0.9,
        8 => 1.0,
        9 | 10 => 1.05,
        _ => 1.27,
    };
    (align, scale)
}

impl Layers {
    /// `s` in a menu.drb Text element moved by (`dx`, `dy`) layout pixels, aligned and sized
    /// as the element says; DS1 draws menu text near-white whatever colour the layout holds.
    fn drb_text(&mut self, p: &opends::drb::Placed, xf: &Xf, d: [f32; 2], s: &str) {
        let (align, scale) = drb_font(p);
        let r = p.rect;
        self.text_box(s, xf.rect([r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]]), xf.px() * scale, align, MENU_TEXT);
    }
}

/// The status column's second and third pages (Toggle Status): menu.drb R02-04 (HP, stamina,
/// equip load, the four weapons' attack, defences) and R02-00 (poise, resistances, item
/// discovery, attunement slots), labelled with menu FMG 1010xx.
fn drb_status_page(l: &mut Layers, world: &World, page: u8, xf: &Xf, d: [f32; 2]) {
    use opends::drb::Shape;
    use opends::equip::{LEFT, LEFT2, RIGHT, RIGHT2};
    let Some((_, h)) = &world.hero else { return };
    let (name, labels) = if page == 1 { ("R02-04", "R02-03_text") } else { ("R02-00", "R02-00_text") };
    let v = drb_dialog(name);
    // DS1 shows only as many spell slots (plate and frame) as the hero has.
    let slots = opends::progress::attunement_slots(world.progress.attrs[1]);
    let unused = |path: &str| (path.contains("icon_plate") || path.contains("icon_frame")) && path.rsplit('_').next().and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n >= slots);
    for p in v.iter().filter(|p| matches!(p.shape, Shape::Sprite { .. }) && p.rect[3] < 720.0 && !unused(&p.path)) {
        let r = p.rect;
        l.drb(p, xf.rect([r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]]), 1.0);
    }
    let gp = &world.params;
    let attrs = world.progress.attrs;
    let ar = |slot: usize| opends::combat::weapon_rating(gp, world.equipment.ids[slot], &attrs).map_or(0, |(a, ..)| a.iter().sum::<f32>().round() as i64).to_string();
    // Strike, slash and thrust: the armour's physical defence changed by its percentages.
    let vs = |field: &str| {
        let armour: f32 = (2..=5)
            .filter_map(|s| {
                let id = world.equipment.ids[s];
                let f = |k: &str| gp.float("EquipParamProtector", id, k).unwrap_or(0.0);
                gp.has("EquipParamProtector", id).then(|| f("defensePhysics") * (1.0 + f(field) / 100.0))
            })
            .sum();
        // Truncated: 20 + 53 x 1.11 shows 78 (the reference walkthrough, part 1, 12:49).
        format!("{}", (world.base_def[0] + armour).floor() as i64)
    };
    let n = |x: f32| format!("{}", x.round() as i64);
    let rows: Vec<(&str, &str, &str, String)> = if page == 1 {
        vec![
            ("text_param-name1", "HP", "text_param0", format!("{}/{}", h.hp.round() as i64, h.max_hp.round() as i64)),
            // DS1 shows the stamina's maximum only (the PTDE screenshot 21_40_37: 145).
            ("text_param-name4", "Stamina", "text_param13", n(h.max_stamina)),
            ("text_param-name11", "Equip Load", "text_param14", format!("{:.1}/{:.1}", world.load[0], world.load[1])),
            ("text_param-name14", "R Weapon 1", "text_param1", ar(RIGHT)),
            ("text_param-name15", "R Weapon 2", "text_param2", ar(RIGHT2)),
            ("text_param-name16", "L Weapon 1", "text_param3", ar(LEFT)),
            ("text_param-name17", "L Weapon 2", "text_param4", ar(LEFT2)),
            ("text_param-name8", "Physical Def.", "text_param5", n(h.def)),
            ("text_param-name6", "VS strike", "text_param6", vs("defenseBlow")),
            ("text_param-name5", "VS slash", "text_param7", vs("defenseSlash")),
            ("text_param-name7", "VS thrust", "text_param8", vs("defenseThrust")),
            ("text_param-name3", "Magic DEF", "text_param9", n(h.def_elem[0])),
            ("text_param-name12", "Flame DEF", "text_param10", n(h.def_elem[1])),
            ("text_param-name13", "Lightning DEF", "text_param11", n(h.def_elem[2])),
        ]
    } else {
        // Resistances: [poison, toxic, bleed, curse].
        let r = h.effects.resist;
        vec![
            ("text_param-name2", "Poise", "text_param2", n(h.max_poise)),
            ("text_param-name3", "Bleed Resist", "text_param0", n(r[2])),
            ("text_param-name1", "Poison Resist", "text_param1", n(r[0])),
            ("text_param-name0", "Curse Resist", "text_param3", n(r[3])),
            ("text_param-name4", "Item Discovery", "text_param4", opends::progress::item_discovery(world.progress.humanity, world.discovery_bonus).to_string()),
            ("text_param-name5", "Attunement Slots", "text_param5", opends::progress::attunement_slots(attrs[1]).to_string()),
        ]
    };
    for (label_el, label, value_el, value) in rows {
        if let Some(t) = el(v, &format!("{labels}/{label_el}")) {
            l.drb_text(t, xf, d, label);
        }
        if let Some(t) = el(v, value_el) {
            l.drb_text(t, xf, d, &value);
        }
    }
}

/// The character's status column of DS1's menus (menu.drb R02-03, at its place beside the
/// inventory and equipment lists): name, covenant, level, souls, the eight attributes and
/// humanity; Toggle Status shows [`drb_status_page`]'s pages instead.
fn drb_status_column(l: &mut Layers, world: &World, name: &str, xf: &Xf) {
    const D: [f32; 2] = [838.0, 135.0];
    if world.status_page > 0 && world.hero.is_some() {
        drb_status_page(l, world, world.status_page, xf, D);
    } else {
        drb_status_attrs(l, world, name, xf, D);
    }
}

/// DS1's Status screen (menu.drb R02; the PTDE screenshot 21_40_37): the status column's three
/// pages side by side under the Status header.
fn drb_status_screen(l: &mut Layers, world: &World, name: &str, w: u32, h: u32) -> bool {
    use opends::drb::Shape;
    let v = drb_dialog("R02");
    if v.is_empty() || world.hero.is_none() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    // The parchment and header, then the three panels' frame (R02_frame_three, which the
    // game puts in R02_BG's empty R02_frame); the pages draw their own contents.
    let frame = drb_dialog("R02_frame_three");
    for p in v.iter().filter(|p| p.path.starts_with("R02_BG/")).chain(frame.iter()).filter(|p| matches!(p.shape, Shape::Sprite { .. }) && p.rect[1] < 720.0 && p.rect[0] >= 0.0) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let Some(t) = el(v, "R02_BG/I02-03/object2") {
        let r = t.rect;
        l.text_box("Status", xf.rect([r[0], r[1], 818.0, r[3]]), px * drb_font(t).1, 0, MENU_TEXT);
    }
    if let Some(t) = el(v, "R02_BG/text_help") {
        l.text_box("View status", xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    let at = |path: &str| el(v, path).map(|p| [p.rect[0], p.rect[1]]);
    drb_status_attrs(l, world, name, &xf, at("R02-03").unwrap_or([96.0, 135.0]));
    drb_status_page(l, world, 1, &xf, at("R02-04").unwrap_or([467.0, 135.0]));
    drb_status_page(l, world, 2, &xf, at("R02-00").unwrap_or([838.0, 135.0]));
    if let Some(t) = el(v, "R02_BG/text_key-guide") {
        let g = guide(&[(Btn::B, "Close")]);
        l.text_box(&g, xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    true
}

/// The status column's first page (menu.drb R02-03) with its top-left at `d`: name,
/// covenant, level, souls, the eight attributes and humanity.
fn drb_status_attrs(l: &mut Layers, world: &World, name: &str, xf: &Xf, d: [f32; 2]) {
    use opends::drb::Shape;
    let v = drb_dialog("R02-03");
    for p in v.iter().filter(|p| matches!(p.shape, Shape::Sprite { .. }) && p.rect[3] < 720.0) {
        let r = p.rect;
        l.drb(p, xf.rect([r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]]), 1.0);
    }
    let p = &world.progress;
    let a = p.attrs;
    let names = opends::progress::ATTR_NAMES;
    // (label element, label, value element, value): menu.msgbnd 101002 Covenant, 101013
    // Level, 101041 Souls, 101012 Humanity.
    let rows: [(&str, &str, &str, String); 13] = [
        ("text_param-name16", "Covenant", "text_param1", String::new()),
        ("text_param-name11", "Level", "text_param2", p.level.to_string()),
        ("text_param-name10", "Souls", "text_param3", p.souls.to_string()),
        ("text_param-name0", names[0], "text_param8", a[0].to_string()),
        ("text_param-name1", names[1], "text_param4", a[1].to_string()),
        ("text_param-name2", names[2], "text_param5", a[2].to_string()),
        ("text_param-name12", names[3], "text_param11", a[3].to_string()),
        ("text_param-name13", names[4], "text_param6", a[4].to_string()),
        ("text_param-name3", names[5], "text_param7", a[5].to_string()),
        ("text_param-name4", names[6], "text_param9", a[6].to_string()),
        ("text_param-name14", names[7], "text_param12", a[7].to_string()),
        ("text_param-name7", "Humanity", "text_param13", p.humanity.to_string()),
        ("", "", "text_param0", name.to_string()),
    ];
    for (label_el, label, value_el, value) in rows {
        if let Some(t) = el(v, &format!("R02-04_text/{label_el}")) {
            l.drb_text(t, xf, d, label);
        }
        if let Some(t) = el(v, value_el) {
            if value_el == "text_param0" {
                // The name sits centred in its box.
                let r = t.rect;
                l.text_box(&value, xf.rect([r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]]), xf.px() * drb_font(t).1, 1, MENU_TEXT);
            } else {
                l.drb_text(t, xf, d, &value);
            }
        }
    }
}

/// The selected item's name and description on the ruled note sheet (menu.drb I02-02's
/// data_add_effect; `bg` is its note sheet group, named differently in I01 and I02).
fn drb_item_text(l: &mut Layers, v: &[opends::drb::Placed<'static>], xf: &Xf, world: &World, it: opends::inventory::Item, bg: &str) {
    let o = [0.0; 2];
    let px = xf.px();
    let sheet = format!("I02-02/data_add_effect/{bg}");
    for p in v.iter().filter(|p| p.path.starts_with(&sheet)) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let Some(t) = el(v, "I02-02/data_add_effect/text_param_name") {
        l.drb_text(t, xf, o, &world.names.name(it.kind, it.id));
    }
    if let Some(t) = el(v, "I02-02/data_add_effect/text_param_caption") {
        let (_, scale) = drb_font(t);
        let (r, tpx) = (xf.rect(t.rect), px * scale);
        // One line per rule of the note sheet: 30 layout pixels, measured on shot06.
        let lh = 30.0 * xf.s;
        // As DS1: the short info, a blank line, the long description (weapons' already
        // starts with their type lines).
        let (wrap_to, mut lines) = (r[2] - r[0], Vec::new());
        let caption = world.names.caption(it.kind, it.id).unwrap_or("");
        if let Some(info) = world.names.info(it.kind, it.id).filter(|i| !caption.contains(i)) {
            for para in info.lines() {
                lines.extend(wrap_w(Face::Menu, para, wrap_to, tpx));
            }
            lines.push(String::new());
        }
        for para in opends::ui::reflow(caption).lines() {
            // Blank lines between paragraphs stay, as in DS1.
            if para.trim().is_empty() {
                lines.push(String::new());
            }
            lines.extend(wrap_w(Face::Menu, para, wrap_to, tpx));
        }
        for (i, s) in lines.iter().enumerate() {
            let y = r[1] + i as f32 * lh;
            if y + lh > r[3] {
                break;
            }
            l.text(s, r[0].round(), y.round(), tpx, MENU_TEXT);
        }
    }
}

/// DS1's weapon scaling letter (menu FMG 102150..102156) for an EquipParamWeapon correct* value.
fn scaling_letter(v: f32) -> &'static str {
    match v {
        v if v >= 140.0 => "S",
        v if v >= 100.0 => "A",
        v if v >= 75.0 => "B",
        v if v >= 50.0 => "C",
        v if v >= 25.0 => "D",
        v if v > 0.0 => "E",
        _ => "-",
    }
}

/// The equipment list's figures page for a weapon, armour piece, or arrows and bolts (menu.drb
/// I02-02 data_simple_arms / armor / arrow; reference shot03), labelled with menu FMG 1021xx-1022xx.
/// Aux effects other than none are left blank (bleed and poison build-up are not read yet).
fn drb_item_figures(l: &mut Layers, v: &[opends::drb::Placed<'static>], xf: &Xf, world: &World, it: opends::inventory::Item) {
    use opends::inventory::{category, ItemKind};
    let o = [0.0; 2];
    let gp = &world.params;
    let set = match it.kind {
        ItemKind::Weapon if category(it.kind, it.id) == 5 => "data_simple_arrow",
        ItemKind::Weapon => "data_simple_arms",
        ItemKind::Protector => "data_simple_armor",
        _ => return,
    };
    let base = format!("I02-02/{set}");
    for p in v.iter().filter(|p| p.path.starts_with(&format!("{base}/BG/"))) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let Some(t) = el(v, &format!("{base}/text_param_name")) {
        l.drb_text(t, xf, o, &world.names.name(it.kind, it.id));
    }
    let t = it.kind.table();
    let row = gp.resolve(t, it.id);
    let f = |k: &str| row.and_then(|r| gp.float(t, r, k)).unwrap_or(0.0);
    let i = |x: f32| format!("{}", x.round() as i64);
    // The description's type lines ("Weapon type: Straight Sword", "Attack type: Regular/Thrust").
    let info = world.names.caption(it.kind, it.id).unwrap_or("");
    let line = |prefix: &str| info.lines().find_map(|s| s.trim().strip_prefix(prefix)).unwrap_or("").trim().to_string();
    // (icon, label element, label, value element, value); "" skips a part.
    let mut rows: Vec<(&str, &str, &str, &str, String)> = Vec::new();
    match set {
        "data_simple_armor" => {
            let vs = |k: &str| i(f("defensePhysics") * (1.0 + f(k) / 100.0));
            rows.extend([
                ("icon_defense_p", "text_defense_p", "PhysDef", "text_param_defense_p", i(f("defensePhysics"))),
                ("icon_defense_d", "text_defense_d", "Strike", "text_param_defense_d", vs("defenseBlow")),
                ("icon_defense_z", "text_defense_z", "Slash", "text_param_defense_z", vs("defenseSlash")),
                ("icon_defense_s", "text_defense_s", "Thrust", "text_param_defense_s", vs("defenseThrust")),
                ("icon_defense_m", "text_defense_m", "MagDEF", "text_param_defense_m", i(f("defenseMagic"))),
                ("icon_defense_f", "text_defense_f", "FireDEF", "text_param_defense_f", i(f("defenseFire"))),
                ("icon_defense_dark", "text_defense_t", "LitngDEF", "text_param_defense_t", i(f("defenseThunder"))),
                ("icon_tolerance_sa", "text_tolerance_sa", "Poise", "text_param_tolerance_sa", i(f("saDurability"))),
                ("icon_tolerance_Hemor", "text_tolerance_Hemor", "Bleed Resist", "text_param_tolerance_Hemor", i(f("resistBlood"))),
                ("icon_tolerance_pois", "text_tolerance_pois", "Poison Resist", "text_param_tolerance_pois", i(f("resistPoison"))),
                ("icon_tolerance_noroi", "text_tolerance_noroi", "Curse Resist", "text_param_tolerance_Curse", i(f("resistCurse"))),
                ("icon_durable", "text_durable", "Durablty", "text_param_durable", format!("{}/{}", i(f("durability")), i(f("durabilityMax")))),
                ("icon_weight", "text_weight", "Weight", "text_param_weight", format!("{:.1}", f("weight"))),
            ]);
        }
        "data_simple_arrow" => {
            rows.extend([
                ("", "text_name_arms_attribute", "Attack Type:", "text_arms_attribute", line("Attack type:")),
                ("", "text_caption", "Weapon Type:", "text_param_caption", line("Weapon type:")),
                ("", "text_attack_name", "ATK", "", String::new()),
                ("icon_attack_p", "text_attack_p", "Physical", "text_param_attack", i(f("attackBasePhysics"))),
                ("icon_attack_m", "text_attack_m", "Magic", "text_param_attack_p", i(f("attackBaseMagic"))),
                ("icon_attack_f", "text_attack_f", "Fire", "text_param_attack_m", i(f("attackBaseFire"))),
                ("icon_attack_t", "text_attack_t", "Lightning", "text_param_attack_t", i(f("attackBaseThunder"))),
            ]);
        }
        _ => {
            // Attack: the base (upgrade included) and what the attributes add.
            let attrs = world.progress.attrs;
            let (with, bare) = (opends::combat::weapon_rating(gp, it.id, &attrs).map(|r| r.0).unwrap_or_default(), opends::combat::weapon_rating(gp, it.id, &[0; 8]).map(|r| r.0).unwrap_or_default());
            let add = |k: usize| format!("+{}", (with[k] - bare[k]).round().max(0.0) as i64);
            rows.extend([
                ("", "text_name_arms_attribute", "Attack Type:", "text_arms_attribute", line("Attack type:")),
                ("", "text_caption", "Weapon Type:", "text_param_caption", line("Weapon type:")),
                ("", "text_attack_name", "ATK", "", String::new()),
                ("icon_attack_p", "text_attack_p", "Physical", "text_param_attack_p", i(bare[0])),
                ("", "", "", "text_param_attack_p_add", add(0)),
                ("icon_attack_m", "text_attack_m", "Magic", "text_param_attack_m", i(bare[1])),
                ("", "", "", "text_param_attack_m_add", add(1)),
                ("icon_attack_f", "text_attack_f", "Fire", "text_param_attack_f", i(bare[2])),
                ("", "", "", "text_param_attack_f_add", add(2)),
                ("icon_attack_t", "text_attack_t", "Lightning", "text_param_attack_t", i(bare[3])),
                ("", "", "", "text_param_attack_t_add", add(3)),
                ("icon_attack_fatal", "text_attack_d", "Critical", "text_param_attack_d", i(100.0 + f("throwAtkRate"))),
                ("", "text_attack_cat_name", "DmgReduction%", "", String::new()),
                ("icon_attack_cut", "text_attack_cut", "Physical", "text_param_p_cut", format!("{:.1}", f("physGuardCutRate"))),
                ("icon_magic_cut", "text_magick_cut", "Magic", "text_param_m_cut", format!("{:.1}", f("magGuardCutRate"))),
                ("icon_fire_cut", "text_fire_cut", "Fire", "text_param_f_cut", format!("{:.1}", f("fireGuardCutRate"))),
                ("icon_dark_cut", "text_t_cut", "Lightning", "text_param_t_cut", format!("{:.1}", f("thunGuardCutRate"))),
                ("icon_receive", "text_receive_name", "Stability", "text_param_receive", i(f("staminaGuardDef"))),
                ("", "text_prpper1", "ParamBonus", "", String::new()),
                ("icon_proper_strength1", "", "", "text_param_Bonus_strength", scaling_letter(f("correctStrength")).into()),
                ("icon_proper_agility1", "", "", "text_param_Bonus_agility", scaling_letter(f("correctAgility")).into()),
                ("icon_proper_magic1", "", "", "text_param_Bonus_magic", scaling_letter(f("correctMagic")).into()),
                ("icon_proper_faith1", "", "", "text_param_Bonus_faith", scaling_letter(f("correctFaith")).into()),
                ("", "text_prpper", "ReqParam", "", String::new()),
                ("icon_proper_strength", "", "", "text_param_proper_strength", i(f("properStrength"))),
                ("icon_proper_agility", "", "", "text_param_proper_agility", i(f("properAgility"))),
                ("icon_proper_magic", "", "", "text_param_proper_magic", i(f("properMagic"))),
                ("icon_proper_faith", "", "", "text_param_proper_faith", i(f("properFaith"))),
                ("", "text_prpper2", "Aux Effects", "", String::new()),
                ("icon_proper_strength2", "", "", "", String::new()),
                ("icon_proper_agility2", "", "", "", String::new()),
                ("icon_proper_magic2", "", "", "", String::new()),
                ("icon_proper_faith2", "", "", "", String::new()),
                ("icon_durable", "text_durable", "Durablty", "text_param_durable", format!("{}/{}", i(f("durability")), i(f("durabilityMax")))),
                ("icon_weight", "text_weight", "Weight", "text_param_weight", format!("{:.1}", f("weight"))),
            ]);
            // No on-hit effect: DS1 shows 0 bleed and poison and no divine or occult.
            if (0..3).all(|k| f(&format!("spEffectBehaviorId{k}")) < 0.0) {
                for (e, s) in [("text_param_proper_strength1", "0"), ("text_param_proper_agility1", "0"), ("text_param_proper_magic1", "-"), ("text_param_proper_faith1", "-")] {
                    rows.push(("", "", "", e, s.into()));
                }
            }
        }
    }
    // Our font runs a little wider than DS1's: texts may run 40 layout pixels past their box
    // on the side away from their alignment ("Attack Type:", "200/200").
    let put = |l: &mut Layers, t: &opends::drb::Placed, s: &str| {
        let (align, scale) = drb_font(t);
        let r = t.rect;
        let r = match align {
            0 => [r[0], r[1], r[2] + 40.0, r[3]],
            2 => [r[0] - 40.0, r[1], r[2], r[3]],
            _ => r,
        };
        l.text_box(s, xf.rect(r), xf.px() * scale, align, MENU_TEXT);
    };
    for (icon, label_el, label, value_el, value) in rows {
        if !icon.is_empty() {
            l.drb_at(v, &format!("{base}/{icon}"), xf, 1.0);
        }
        if let Some(t) = el(v, &format!("{base}/{label_el}")).filter(|_| !label_el.is_empty()) {
            put(l, t, label);
        }
        if let Some(t) = el(v, &format!("{base}/{value_el}")).filter(|_| !value_el.is_empty()) {
            put(l, t, &value);
        }
    }
}

/// One row of DS1's item list (menu.drb I02-02, shared by the inventory and the equipment
/// screen's item list): the cursor ink, icon and count, and the name with the weapon or armour
/// figures (or the first line of the description); only the icon while `detail` shows the
/// selected item's text.
fn drb_list_row(l: &mut Layers, v: &[opends::drb::Placed<'static>], xf: &Xf, world: &World, female: bool, k: usize, it: opends::inventory::Item, on: bool, detail: bool) {
    use opends::inventory::{category, ItemKind};
    let o = [0.0; 2];
    let gp = &world.params;
    if on {
        // The ink marks the whole row, or only the icon while the text shows details.
        let (ink, row) = if detail { ("I02-02/list_cursor/cursor_ink_0_0", format!("I02-02/cursor{k}_0")) } else { ("I02-02/list_cursor/cursor_ink_0_0", format!("I02-02/list_cursor{k}_0")) };
        if let (Some(ink), Some(row)) = (el(v, ink), el(v, &row)) {
            l.drb(ink, xf.rect(row.rect), 1.0);
        }
    }
    if let Some(i) = opends::icons::icon_id(gp, it.kind, it.id, female) {
        l.drb_at(v, &format!("I02-02/button{k}_0/icon_plate_0"), &xf, 1.0);
        if let Some(p) = el(v, &format!("I02-02/button{k}_0/icon")) {
            l.icons.push((i, xf.rect(p.rect), [1.0; 4]));
        }
    }
    // `num` 0: no count (the shop, whose icons carry none; "Held" is in its column).
    let held = if it.num == 0 { 0 } else { world.inventory.count(it.kind, it.id).max(it.num) };
    if held > 1 || it.num > 0 && it.kind == ItemKind::Goods && category(it.kind, it.id) == 0 {
        if let Some(t) = el(v, &format!("I02-02/button{k}_0/text_number")) {
            l.drb_at(v, &format!("I02-02/button{k}_0/number_BG/icon_number_line"), &xf, 1.0);
            l.drb_text(t, &xf, o, &held.to_string());
        }
    }
    if detail {
        return;
    }
    let t = it.kind.table();
    let row = gp.resolve(t, it.id);
    let f = |key: &str| row.and_then(|r| gp.float(t, r, key)).unwrap_or(0.0);
    let (set, fields): (&str, Vec<(&str, &str, String)>) = match it.kind {
        // Arrows and bolts: attack only (list_arrow).
        ItemKind::Weapon if category(it.kind, it.id) == 5 => (
            "list_arrow",
            vec![
                ("icon_attack_p", "text_param_attack_p", format!("{}", f("attackBasePhysics") as i64)),
                ("icon_attack_m", "text_param_attack_m", format!("{}", f("attackBaseMagic") as i64)),
                ("icon_attack_f", "text_param_attack_f", format!("{}", f("attackBaseFire") as i64)),
                ("icon_attack_d", "text_param_attack_t", format!("{}", f("attackBaseThunder") as i64)),
            ],
        ),
        ItemKind::Weapon => (
            "list_arms",
            vec![
                ("icon_attack_p", "text_param_attack_p", format!("{}", f("attackBasePhysics") as i64)),
                ("icon_attack_m", "text_param_attack_m", format!("{}", f("attackBaseMagic") as i64)),
                ("icon_attack_f", "text_param_attack_f", format!("{}", f("attackBaseFire") as i64)),
                ("icon_attack_d", "text_param_attack_t", format!("{}", f("attackBaseThunder") as i64)),
                ("icon_durable", "text_param_durable", format!("{}", f("durabilityMax").max(f("durability")) as i64)),
                ("icon_weight1", "text_param_weight", format!("{:.1}", f("weight"))),
            ],
        ),
        ItemKind::Protector => (
            "list_armor",
            vec![
                ("icon_defense_p", "text_param_defense_p", format!("{}", f("defensePhysics") as i64)),
                ("icon_defense_m", "text_param_defense_m", format!("{}", f("defenseMagic") as i64)),
                ("icon_defense_f", "text_param_defense_f", format!("{}", f("defenseFire") as i64)),
                ("icon_defense_d", "text_param_defense_t", format!("{}", f("defenseThunder") as i64)),
                ("icon_durable", "text_param_durable", format!("{}", f("durabilityMax").max(f("durability")) as i64)),
                ("icon_weight", "text_param_weight", format!("{:.1}", f("weight"))),
            ],
        ),
        _ => ("list_item", Vec::new()),
    };
    let base = format!("I02-02/data_list/list{k}/{set}");
    if let Some(t) = el(v, &format!("{base}/text_param_name")) {
        l.drb_text(t, &xf, o, &world.names.name(it.kind, it.id));
    }
    for (icon, text, value) in &fields {
        l.drb_at(v, &format!("{base}/{icon}"), &xf, 1.0);
        if let Some(t) = el(v, &format!("{base}/{text}")) {
            l.drb_text(t, &xf, o, value);
        }
    }
    if fields.is_empty() {
        let caption = world.names.info(it.kind, it.id).unwrap_or("").lines().next().unwrap_or("").to_string();
        if let Some(t) = el(v, &format!("{base}/text_param_caption")) {
            l.drb_text(t, &xf, o, &caption);
        }
    }
}

fn drb_inventory(l: &mut Layers, world: &World, class: &str, female: bool, sel: usize, w: u32, h: u32) -> bool {
    use opends::inventory::category;
    let v = drb_dialog("I01");
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    let o = [0.0; 2];
    let items = &world.inventory.items;
    for p in v.iter().filter(|p| p.path.starts_with("BG/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    // Header: title, and the subtitle on the line below (menu FMG 80 11001 "Select an item
    // to examine", as part 3 and a PTDE screenshot show; with the item menu open, what
    // its lit entry does).
    use opends::game::{ItemPopup, ITEM_MENU_HELP};
    if let Some(t) = el(v, "BG/I02-03/object2") {
        l.drb_text(t, &xf, o, "Inventory");
    }
    let subtitle = match world.item_popup {
        None => "Select an item to examine",
        Some(ItemPopup::Menu(k)) => ITEM_MENU_HELP[k.min(3)],
        Some(ItemPopup::Drop { .. }) => ITEM_MENU_HELP[1],
        Some(ItemPopup::Move) => "Select a new spot for selected item",
        Some(ItemPopup::Reset { .. }) => ITEM_MENU_HELP[3],
    };
    if let Some(t) = el(v, "BG/I02-03/text") {
        l.text_box(subtitle, xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    // Tabs.
    let cur = items.get(sel).map_or(0, |it| category(it.kind, it.id));
    for c in 0..8 {
        l.drb_at(v, &format!("I02-02/tab_select/ItemIcon0_{c}"), &xf, 1.0);
        if c == cur {
            // The selected tab's icon turns copper (tab_changeover; tint measured on shot05).
            if let Some(s) = l.sprites.last_mut() {
                s.3 = [0.71, 0.47, 0.33, 1.0];
            }
        }
        if !items.iter().any(|it| category(it.kind, it.id) == c) {
            l.drb_at(v, &format!("I02-02/tab_select/blackout0_{c}"), &xf, 1.0);
        }
    }
    if let (Some(cursor), Some(base), Some(slot)) = (el(v, "I02-02/tab_select/tab_cursor/I01_tab_cursor"), el(v, "I02-02/tab_select/tab_cursor0_0"), el(v, &format!("I02-02/tab_select/tab_cursor0_{cur}"))) {
        let (dx, dy) = (slot.rect[0] - base.rect[0], slot.rect[1] - base.rect[1]);
        let r = cursor.rect;
        l.drb(cursor, xf.rect([r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy]), 1.0);
    }
    // The list frame: the icon column, its scroll arrows, the lines between rows.
    for p in v.iter().filter(|p| p.path.starts_with("I02-02/I01_frame_small/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    for p in ["I02-02/Equip_line1", "I02-02/Equip_line2"] {
        l.drb_at(v, p, &xf, 1.0);
    }
    let detail = world.item_view;
    if !detail {
        for k in 0..3 {
            l.drb_at(v, &format!("I02-02/data_list/I01_frame_small_line/decoration_line{k}"), &xf, 1.0);
        }
    }
    // Rows: the selected item's category, four at a time.
    let members: Vec<usize> = (0..items.len()).filter(|&i| category(items[i].kind, items[i].id) == cur).collect();
    let pos = members.iter().position(|&i| i == sel).unwrap_or(0);
    let first = opends::ui::Layout::scroll(members.len(), pos, 4).next().unwrap_or(0);
    // Scroll bar: the thumb's share and place of the track are the visible rows'.
    if let Some(bar) = el(v, "I02-02/scrollbar") {
        let n = members.len().max(1) as f32;
        let r = bar.rect;
        let (len, share) = (r[3] - r[1], (4.0 / n).min(1.0));
        let top = r[1] + len * first as f32 / n;
        // Its red reads as dark rust on the parchment in DS1.
        l.drb(bar, xf.rect([r[0], top, r[2], top + len * share]), 0.45);
    }
    for (k, m) in opends::ui::Layout::scroll(members.len(), pos, 4).enumerate() {
        drb_list_row(l, v, &xf, world, female, k, items[members[m]], m == pos, detail);
    }
    // Toggle Display: the selected item's name, figures and description fill the list's
    // text area on DS1's ruled note sheet.
    if let (true, Some(it)) = (detail, items.get(sel)) {
        drb_item_text(l, v, &xf, world, *it, "I01_simple_BG_small1/");
    }
    drb_status_column(l, world, class, &xf);
    // Key guide (menu FMG 79 11001), with this port's keys; the item menu's own (part 3 at
    // 59:37: Select, Enter, Close).
    if let Some(r) = el(v, "I02-02/Equip_line2").map(|p| xf.rect([p.rect[0], p.rect[3] + 6.0, 1200.0, p.rect[3] + 34.0])) {
        let g = match world.item_popup {
            None => guide(&[(Btn::DpadUD, "Select"), (Btn::A, "Item Menu"), (Btn::B, "Close"), (Btn::X, "Toggle Display"), (Btn::Y, "Toggle Status")]),
            Some(_) => guide(&[(Btn::DpadUD, "Select"), (Btn::A, "Enter"), (Btn::B, "Close")]),
        };
        l.text_box(&g, r, px * 0.9, 0, MENU_TEXT);
    }
    if let (Some(p), Some(it)) = (world.item_popup, items.get(sel)) {
        let mut q = Layers::default();
        match p {
            ItemPopup::Menu(k) => {
                let on = [world.item_usable(*it), world.item_droppable(*it), true, true];
                drb_item_menu(&mut q, &xf, k, on);
            }
            ItemPopup::Drop { n, ok } if it.num > 1 => drb_item_question(&mut q, &xf, &["Drop item.", "Specify quantity."], Some(&format!("{n:02}")), ok),
            ItemPopup::Drop { ok, .. } => drb_item_question(&mut q, &xf, &["Drop item"], None, ok),
            ItemPopup::Reset { ok } => drb_item_question(&mut q, &xf, &["Reset item order?"], None, ok),
            ItemPopup::Move => {}
        }
        l.over = Some(Box::new(q));
    }
    true
}

/// The item menu's box (part 3 at 59:37, measured at 640x360 and doubled): near black over
/// the list's right half and the status column (346..924 x 216..510), faint rules every 30
/// px, the entries centred at 636 with DS1's ink bar under the lit one.
fn drb_item_box(l: &mut Layers, xf: &Xf, first_rule: f32) {
    l.sprites.push((usize::MAX, xf.rect([346.0, 216.0, 924.0, 510.0]), [0.0; 4], [0.004, 0.004, 0.004, 0.97], false, 0));
    let mut y = first_rule;
    while y < 500.0 {
        l.sprites.push((usize::MAX, xf.rect([366.0, y, 914.0, y + 3.0]), [0.0; 4], [0.055, 0.05, 0.04, 1.0], false, 0));
        y += 30.0;
    }
}

/// [`opends::game::ITEM_MENU`] in its box with entry `sel` lit; entries `on` false are dimmed.
/// [?] DS1's look for an entry that can't be taken (a key's Drop) is unseen.
fn drb_item_menu(l: &mut Layers, xf: &Xf, sel: usize, on: [bool; 4]) {
    let px = xf.px();
    drb_item_box(l, xf, 279.0);
    let row = |k: usize| [496.0, 254.0 + 30.0 * k as f32, 784.0, 286.0 + 30.0 * k as f32];
    if let Some(ink) = el(drb_dialog("F05-00"), "cursor/cursor_ink_0_0") {
        l.drb(ink, xf.rect(row(sel.min(3))), 1.0);
    }
    for (k, s) in opends::game::ITEM_MENU.iter().enumerate() {
        let c = if on[k] { MENU_TEXT } else { [0.42, 0.42, 0.42, 1.0] };
        l.text_box(s, xf.rect(row(k)), px * 0.95, 1, c);
    }
}

/// A question in the item box (part 3 at 59:52: the lines at 253 and 283, the number between
/// arrows at 343, OK and CANCEL at 425..449, as the shop's number box), `sel` lit.
fn drb_item_question(l: &mut Layers, xf: &Xf, lines: &[&str], number: Option<&str>, sel: usize) {
    let px = xf.px();
    drb_item_box(l, xf, 249.0);
    let buttons = [[448.0, 425.0, 622.0, 449.0], [643.0, 425.0, 817.0, 449.0]];
    if let Some(ink) = el(drb_dialog("F05-00"), "cursor/cursor_ink_0_0") {
        l.drb(ink, xf.rect(buttons[sel.min(1)]), 1.0);
    }
    // Two lines at 253 and 283; one alone sits between them.
    let top = if lines.len() == 1 { 268.0 } else { 253.0 };
    for (i, s) in lines.iter().enumerate() {
        let y = top + 30.0 * i as f32;
        l.text_box(s, xf.rect([346.0, y - 16.0, 924.0, y + 16.0]), px, 1, MENU_TEXT);
    }
    if let Some(n) = number {
        for (name, y) in [("arrow_up00", 306.0), ("arrow_down00", 367.0)] {
            if let Some(a) = el(drb_dialog(name), "arrow") {
                l.drb(a, xf.rect([622.0, y, 658.0, y + 22.0]), 1.0);
            }
        }
        l.text_box(n, xf.rect([346.0, 328.0, 924.0, 358.0]), px, 1, MENU_TEXT);
    }
    for (r, s) in buttons.iter().zip(["OK", "CANCEL"]) {
        l.text_box(s, xf.rect(*r), px, 1, MENU_TEXT);
    }
}

/// The Level Up screen's figures for attributes `attrs` (menu.drb C01-04's fields, in order:
/// HP, stamina, equip load, the four weapons' attack, physical defence and VS strike, slash
/// and thrust, magic, flame and lightning defence; poise, bleed, poison and curse resistance,
/// item discovery, attunement slots).
fn level_figures(world: &World, attrs: [i64; 8]) -> Vec<String> {
    use opends::equip::{LEFT, LEFT2, RIGHT, RIGHT2};
    let gp = &world.params;
    let p = opends::progress::Progress { attrs, ..world.progress.clone() };
    let Some((_, h)) = &world.hero else { return Vec::new() };
    let n = |x: f32| format!("{}", x.round() as i64);
    let ar = |slot: usize| opends::combat::weapon_rating(gp, world.equipment.ids[slot], &attrs).map_or(0, |(a, ..)| a.iter().sum::<f32>().round() as i64).to_string();
    let base = opends::progress::base_defences(gp, &p);
    let s = opends::equip::stats(gp, &world.equipment);
    let vs = |field: &str| {
        let armour: f32 = (2..=5)
            .filter_map(|k| {
                let id = world.equipment.ids[k];
                let f = |key: &str| gp.float("EquipParamProtector", id, key).unwrap_or(0.0);
                gp.has("EquipParamProtector", id).then(|| f("defensePhysics") * (1.0 + f(field) / 100.0))
            })
            .sum();
        format!("{}", (base[0] + armour).floor() as i64)
    };
    // Resistances: [poison, toxic, bleed, curse].
    let res = opends::progress::base_resist(gp, &p).unwrap_or(opends::actor::HERO_RESIST);
    let r = |k: usize| n(res[k] + world.armour_resist[k]);
    vec![
        n(p.max_hp()),
        n(p.max_stamina()),
        format!("{:.1}", opends::equip::equip_load(attrs[opends::progress::END], h.effects.mods().weight_rate)),
        ar(RIGHT),
        ar(RIGHT2),
        ar(LEFT),
        ar(LEFT2),
        n(base[0] + s.def_phys),
        vs("defenseBlow"),
        vs("defenseSlash"),
        vs("defenseThrust"),
        n(base[1] + s.def_elem[0]),
        n(base[2] + s.def_elem[1]),
        n(base[3] + s.def_elem[2]),
        n(h.max_poise),
        r(2),
        r(0),
        r(3),
        opends::progress::item_discovery(world.progress.humanity, world.discovery_bonus).to_string(),
        opends::progress::attunement_slots(attrs[1]).to_string(),
    ]
}

/// DS1's Level Up screen (menu.drb C01; the reference walkthrough part 1, 12:49): the header, the
/// attributes with souls and their cost (C01-03), and every figure now and with the pending
/// points (C01-04). Left/right on an attribute (◄ ►) adds or takes back a point, ACCEPT
/// spends them (Reverse Hollowing is the bonfire menu's, as in DS1).
fn drb_level_up(l: &mut Layers, world: &World, class: &str, m: &opends::progress::LevelMenu, w: u32, h: u32) -> bool {
    use opends::drb::Shape;
    let v = drb_dialog("C01");
    if v.is_empty() || world.hero.is_none() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    let o = [0.0; 2];
    let p = &world.progress;
    // Parchment, the Level Up header, frames, rules and the figures' icons. Templates such as
    // cursors are parked off-screen; C01-04 also holds the weapon, bow and catalyst pages, and
    // the attunement slots' plates wait for spells.
    for q in v.iter().filter(|q| matches!(q.shape, Shape::Sprite { .. })) {
        let (r, path) = (q.rect, q.path.as_str());
        let parked = r[1] >= 720.0 || r[3] <= 0.0 || r[0] < 0.0;
        let keep = match path.strip_prefix("C01-04/") {
            Some(rest) => rest.starts_with("data_simple_status/") && !["icon_plate", "icon_frame", "/icon0_"].iter().any(|k| path.contains(k)),
            None => !["category_human", "cursor", "arrow"].iter().any(|k| path.contains(k)),
        };
        if keep && !parked {
            l.drb(q, xf.rect(r), 1.0);
        }
    }
    let rows = opends::progress::LevelMenu::rows(p);
    // The pending points as ACCEPT would spend them.
    let q = m.preview(p).unwrap_or_else(|| p.clone());
    if m.sel < 8 {
        for side in ["left", "right"] {
            if let Some(a) = el(v, &format!("C01-03/arrow{}_0/arrow_{side}/arrow", m.sel)) {
                l.drb(a, xf.rect(a.rect), 1.0);
            }
        }
    }
    let cursor = if m.sel + 1 == rows { "C01-03/cursor1_0".to_string() } else { format!("C01-03/cursor0_{}", m.sel.min(7)) };
    if let (Some(ink), Some(c)) = (el(v, "C01-03/cursor0/cursor_ink_0_0"), el(v, &cursor)) {
        l.drb(ink, xf.rect(c.rect), 1.0);
    }
    // DS1 draws what the pending points change in blue (part 1, 12:50-12:57).
    let mut put = |path: &str, s: &str, changed: bool| {
        if let Some(t) = el(v, path) {
            if changed {
                let (align, scale) = drb_font(t);
                l.text_box(s, xf.rect(t.rect), px * scale, align, LEVEL_CHANGED);
            } else {
                l.drb_text(t, &xf, o, s);
            }
        }
    };
    put("C01_BG/C01_category_lvup/object2", "Level Up", false);
    put("C01_BG/text_help", "Select a parameter to boost", false);
    put("C01-03/text_param_name", class, false);
    let labels = [("11", "Level"), ("10", "Souls"), ("5", "ReqSouls"), ("0", "Vitality"), ("1", "Attunement"), ("2", "Endurance"), ("12", "Strength"), ("13", "Dexterity"), ("3", "Resistance"), ("4", "Intelligence"), ("14", "Faith"), ("7", "Humanity")];
    for (k, s) in labels {
        put(&format!("C01-03/BG/text_param-name{k}"), s, false);
    }
    put("C01-03/text_param_level", &q.level.to_string(), q.level != p.level);
    put("C01-03/text_param_soul", &q.souls.to_string(), false);
    put("C01-03/text_param_cost", &q.next_cost().to_string(), false);
    for ((field, a), was) in ["vitality", "will", "endure", "strength", "dexter", "durability", "intellect", "force"].iter().zip(q.attrs).zip(p.attrs) {
        put(&format!("C01-03/text_param_{field}"), &a.to_string(), a != was);
    }
    put("C01-03/text_param_heroic", &p.humanity.to_string(), false);
    put("C01-03/text_param4", "ACCEPT", false);
    // Middle and right: labels as on the status pages, then now > after.
    let mid = [("1", "HP"), ("4", "Stamina"), ("11", "Equip Load"), ("14", "R Weapon 1"), ("15", "R Weapon 2"), ("16", "L Weapon 1"), ("17", "L Weapon 2"), ("8", "Physical Def."), ("6", "VS strike"), ("5", "VS slash"), ("7", "VS thrust"), ("3", "Magic DEF"), ("12", "Flame DEF"), ("13", "Lightning DEF")];
    for (k, s) in mid {
        put(&format!("C01-04/data_simple_status/R02-03_text/text_param-name{k}"), s, false);
    }
    let right = [("2", "Poise"), ("3", "Bleed Resist"), ("1", "Poison Resist"), ("0", "Curse Resist"), ("4", "Item Discovery"), ("5", "Attunement Slots")];
    for (k, s) in right {
        put(&format!("C01-04/data_simple_status/R02-00_text/text_param-name{k}"), s, false);
    }
    let now = level_figures(world, p.attrs);
    let after = level_figures(world, q.attrs);
    let fields = ["hp", "st", "weight", "atkr1", "atkr2", "atkl1", "atkl2", "defense", "defense_d", "defense_z", "defense_s", "defense_m", "defense_f", "defense_t", "tolerance_b1", "tolerance_b", "tolerance_poi", "tolerance_c", "drop", "magic"];
    for ((f, a), b) in fields.iter().zip(&now).zip(&after) {
        put(&format!("C01-04/data_simple_status/text_param_before_{f}"), a, false);
        put(&format!("C01-04/data_simple_status/text_param_after_{f}"), b, a != b);
    }
    if let Some(t) = el(v, "C01_BG/text_key-guide") {
        let g = guide(&[(Btn::DpadUD, "Select"), (Btn::DpadLR, "Change"), (Btn::A, "Enter"), (Btn::B, "Exit"), (Btn::Y, "Initialize")]);
        l.text_box(&g, xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    if let Some(c) = m.confirm {
        let mut o = Layers::default();
        // DS1's questions (menu FMG 78, `Ask`) with OK / CANCEL (part 1, 12:57).
        drb_question(&mut o, &xf, m.ask.text(), ["OK", "CANCEL"], c);
        l.over = Some(Box::new(o));
    }
    true
}

/// Rows of C05's spell list on screen at once.
const ATTUNE_ROWS: usize = 4;

/// DS1's Attune Magic screen (menu.drb C05): the parchment headed "Attune Magic", the row of
/// attunement slots (as many cells as the hero has, the attuned spells' icons in them, a
/// two-slot spell in two), the owned spells four at a time (icon with the "E" mark when
/// attuned, name, Intelligence and Faith needed, uses, slots it takes, its kind) with the ink
/// cursor, and on the right the status column, as C05 places R02-03/R02-04/R02-00 where the
/// inventory has it (its C05_magic_status box is parked off screen).
fn drb_attune(l: &mut Layers, world: &World, class: &str, female: bool, sel: usize, w: u32, h: u32) -> bool {
    use opends::drb::Shape;
    use opends::inventory::ItemKind;
    let v = drb_dialog("C05");
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    let o = [0.0; 2];
    let gp = &world.params;
    // (data_simple_magic: Toggle Display's description sheet, in place of the list.)
    let skip = ["cursor", "button", "/list", "grayout", "blackout", "number_BG", "icon_plate", "slot_frame", "tab_nomal", "scrollbar", "icon_attack", "icon_owner", "data_simple_magic"];
    for q in v.iter().filter(|q| matches!(q.shape, Shape::Sprite { .. })) {
        let r = q.rect;
        let parked = r[1] >= 720.0 || r[3] <= 0.0 || r[0] < 0.0 || r[2] > 1280.0;
        // The status pages draw through the status column below.
        if !parked && !q.path.starts_with("R02-") && !skip.iter().any(|k| q.path.contains(k)) {
            l.drb(q, xf.rect(r), 1.0);
        }
    }
    let put = |l: &mut Layers, path: &str, s: &str| {
        if let Some(t) = el(v, path) {
            l.drb_text(t, &xf, o, s);
        }
    };
    if let Some(t) = el(v, "BG/C05_category_name/object2") {
        let r = t.rect;
        l.text_box("Attune Magic", xf.rect([r[0], r[1], 818.0, r[3]]), px * drb_font(t).1, 0, MENU_TEXT);
    }
    // The slot row: one cell per slot the hero has; spells fill them in order.
    let slots = world.attune_slots().min(opends::equip::SPELL_SLOTS);
    for k in 0..slots {
        l.drb_at(v, &format!("C05-00/slot_data/slot_frame{k}"), &xf, 1.0);
    }
    // The cells are C05's 40x50 button dialogs (the game halves their 80x90 icon); a spell
    // that takes two slots shows again, dimmed, in its second.
    let mut cell = 0;
    for &id in world.equipment.spells.iter().filter(|&&s| s > 0) {
        for k in 0..opends::equip::slot_cost(gp, id) {
            if let (Some(i), Some(p)) = (opends::icons::icon_id(gp, ItemKind::Goods, id, female), el(v, &format!("C05-00/slot_data/button{}_0", cell + k))) {
                l.icons.push((i, xf.rect(p.rect), [1.0, 1.0, 1.0, if k == 0 { 1.0 } else { 0.45 }]));
            }
        }
        cell += opends::equip::slot_cost(gp, id);
    }
    put(l, "C05-00/slot_data/text_slot", "Slots");
    put(l, "C05-00/slot_data/text_slot_param", &format!("{}/{}", world.equipment.slots_used(gp), slots));
    // The owned spells, a page of four around the cursor.
    let spells = opends::equip::owned_spells(gp, &world.inventory.items);
    let first = sel.saturating_sub(ATTUNE_ROWS - 1);
    for (k, &id) in spells.iter().enumerate().skip(first).take(ATTUNE_ROWS) {
        let row = k - first;
        let base = format!("C05-00/data_list/list{row}");
        if k == sel {
            if let (Some(ink), Some(r)) = (el(v, "C05-00/list_cursor/cursor_ink_0_0"), el(v, &base)) {
                l.drb(ink, xf.rect([103.0, r.rect[1] - 4.0, 739.0, r.rect[3] + 1.0]), 1.0);
            }
        }
        if let Some(i) = opends::icons::icon_id(gp, ItemKind::Goods, id, female) {
            l.drb_at(v, &format!("{base}/icon/icon_plate_0"), &xf, 1.0);
            if let Some(p) = el(v, &format!("{base}/icon/icon")) {
                l.icons.push((i, xf.rect(p.rect), [1.0; 4]));
            }
        }
        if world.equipment.spells.contains(&id) {
            l.drb_at(v, &format!("{base}/icon/icon_owner0"), &xf, 1.0);
        }
        let r = gp.resolve("Magic", id);
        let int = |f: &str| r.and_then(|r| gp.int("Magic", r, f)).unwrap_or(0);
        let kind = match int("ezStateBehaviorType") {
            1 => "Miracle",
            2 => "Pyromancy",
            _ => "Sorcery",
        };
        put(l, &format!("{base}/text_param_name"), &world.names.name(ItemKind::Goods, id));
        put(l, &format!("{base}/text_magic"), "Type");
        put(l, &format!("{base}/text_param_magic_attribute"), kind);
        put(l, &format!("{base}/text_magic_times"), "Uses");
        put(l, &format!("{base}/text_param_magic_times"), &int("maxQuantity").to_string());
        put(l, &format!("{base}/txt_slot"), "Slots");
        put(l, &format!("{base}/text_param_slot"), &opends::equip::slot_cost(gp, id).to_string());
        // Requirements: Intelligence (sorceries) or Faith (miracles), as the icons show.
        for (icon, text, need) in [("icon_attack_p", "text_param_proper_magic", int("requirementIntellect")), ("icon_attack_m", "text_param_proper_faith", int("requirementFaith"))] {
            l.drb_at(v, &format!("{base}/{icon}"), &xf, 1.0);
            put(l, &format!("{base}/{text}"), &need.to_string());
        }
    }
    if spells.is_empty() {
        if let Some(r) = el(v, "C05-00/data_list/list0/text_param_name") {
            l.text_box("No spells", xf.rect(r.rect), px, 0, MENU_TEXT);
        }
    }
    drb_status_column(l, world, class, &xf);
    let g = guide(&[(Btn::DpadUD, "Select"), (Btn::A, "Attune / Remove"), (Btn::B, "Back")]);
    l.text_box(&g, xf.rect([120.0, 646.0, 1160.0, 684.0]), px * 0.9, 0, MENU_TEXT);
    true
}

/// DS1's confirmation box over a menu (Level Up's ACCEPT, part 1 at 12:57: 345..935 x
/// 250..470, the question centred near the top, a rule, the two answers with the ink cursor on
/// `sel`), built from menu.drb F05-00's pieces: its dark band, rule and cursor ink.
fn drb_question(l: &mut Layers, xf: &Xf, question: &str, answers: [&str; 2], sel: usize) {
    drb_box(l, xf, question, &answers, sel);
}

/// The purchase box with DS1's number between up and down arrows (part 3, 24:32-24:58,
/// measured at 1280x720): the question higher (252), the number at 342, and OK and CANCEL
/// closer together (centred 537 and 730 at 434) than in the plain box.
fn drb_number_box(l: &mut Layers, xf: &Xf, question: &str, number: &str, sel: usize) {
    let v = drb_dialog("F05-00");
    let px = xf.px();
    l.sprites.push((usize::MAX, xf.rect([350.0, 226.0, 930.0, 464.0]), [0.0; 4], [0.02, 0.02, 0.02, 0.9], false, 0));
    if let Some(bg) = el(v, "R03_bg_2line/R03_BG_0") {
        l.drb(bg, xf.rect([345.0, 220.0, 935.0, 470.0]), 1.0);
    }
    if let Some(rule) = el(v, "Equip_frame_1") {
        l.drb(rule, xf.rect([365.0, 396.0, 915.0, 402.0]), 1.0);
    }
    let buttons = [[451.0, 420.0, 623.0, 448.0], [644.0, 420.0, 816.0, 448.0]];
    if let Some(ink) = el(v, "cursor/cursor_ink_0_0") {
        l.drb(ink, xf.rect(buttons[sel.min(1)]), 1.0);
    }
    l.text_box(question, xf.rect([345.0, 236.0, 935.0, 268.0]), px, 1, MENU_TEXT);
    for (name, y) in [("arrow_up00", 305.0), ("arrow_down00", 367.0)] {
        if let Some(a) = el(drb_dialog(name), "arrow") {
            l.drb(a, xf.rect([622.0, y, 658.0, y + 22.0]), 1.0);
        }
    }
    l.text_box(number, xf.rect([345.0, 328.0, 935.0, 358.0]), px, 1, MENU_TEXT);
    for (r, s) in buttons.iter().zip(["OK", "CANCEL"]) {
        l.text_box(s, xf.rect(*r), px, 1, MENU_TEXT);
    }
}

/// The same box with a lone OK under a notice ("Insufficient souls").
fn drb_notice(l: &mut Layers, xf: &Xf, notice: &str) {
    drb_box(l, xf, notice, &["OK"], 0);
}

/// F05's box: the text, a rule, and one or two answers (one: centred) with the ink on `sel`.
fn drb_box(l: &mut Layers, xf: &Xf, question: &str, answers: &[&str], sel: usize) {
    let v = drb_dialog("F05-00");
    let px = xf.px();
    // The band's edges are soft: a dark backing keeps the screen's text out of the box.
    l.sprites.push((usize::MAX, xf.rect([350.0, 256.0, 930.0, 464.0]), [0.0; 4], [0.02, 0.02, 0.02, 0.9], false, 0));
    if let Some(bg) = el(v, "R03_bg_2line/R03_BG_0") {
        l.drb(bg, xf.rect([345.0, 250.0, 935.0, 470.0]), 1.0);
    }
    if let Some(rule) = el(v, "Equip_frame_1") {
        l.drb(rule, xf.rect([365.0, 392.0, 915.0, 398.0]), 1.0);
    }
    let buttons: &[[f32; 4]] = if answers.len() == 1 { &[[516.0, 426.0, 764.0, 454.0]] } else { &[[383.0, 426.0, 631.0, 454.0], [649.0, 426.0, 897.0, 454.0]] };
    if let Some(ink) = el(v, "cursor/cursor_ink_0_0") {
        l.drb(ink, xf.rect(buttons[sel.min(buttons.len() - 1)]), 1.0);
    }
    // One line centred at 322 as in the video; more lines (FMG "\n") around it.
    let lines: Vec<&str> = question.lines().collect();
    let top = 322.0 - 32.0 * lines.len() as f32 / 2.0;
    for (i, s) in lines.iter().enumerate() {
        let y = top + 32.0 * i as f32;
        l.text_box(s, xf.rect([345.0, y, 935.0, y + 32.0]), px, 1, MENU_TEXT);
    }
    for (r, s) in buttons.iter().zip(answers) {
        l.text_box(s, xf.rect(*r), px, 1, MENU_TEXT);
    }
}

/// DS1's equipment screen (menu.drb I02, measured on a PTDE screenshot): the slot
/// grid (I02-00), the selected slot's name and item under it, the status column and the key
/// guide. Texts are DS1's (menu FMG 110001, 12000, 1120xx, 22010) with this port's keys.
fn drb_equipment(l: &mut Layers, world: &World, class: &str, female: bool, m: &opends::game::EquipMenu, w: u32, h: u32) -> bool {
    use opends::equip::{cell_name, is_bare, slot_kind, Cell, BARE, ESTUS, GRID};
    use opends::inventory::{Item, ItemKind};
    let v = drb_dialog("I02");
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    let o = [0.0; 2];
    drb_equip_header(l, v, &xf);
    // The grid's frames, category icons and rules.
    for p in v.iter().filter(|p| p.path.starts_with("I02-00/") && !p.path.starts_with("I02-00/button") && !p.path.starts_with("I02-00/cursor")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    let (row, col) = m.cell;
    if let (Some(ink), Some(c)) = (el(v, "I02-00/cursor/cursor_ink_0_0"), el(v, &format!("I02-00/cursor{row}_{col}"))) {
        l.drb(ink, xf.rect(c.rect), 1.0);
    }
    let gp = &world.params;
    let estus = world.hero.as_ref().map_or(0, |(_, h)| h.estus.charges as i64);
    // A cell's item and, for usable items and ammo, the count under it (Estus charges).
    let held = |c: Cell| -> Option<(Item, Option<i64>)> {
        let id = world.held(c);
        match c {
            Cell::Slot(s) => (!is_bare(s, id)).then_some((Item { kind: slot_kind(s), id, num: 1 }, None)),
            _ if id < 0 => None,
            Cell::Quick(_) => {
                let n = if id == ESTUS { estus } else { world.inventory.count(ItemKind::Goods, id) as i64 };
                // The empty flask (goods 200) once the charges are gone, as on the HUD.
                let shown = if id == ESTUS && estus == 0 { 200 } else { id };
                Some((Item { kind: ItemKind::Goods, id: shown, num: 1 }, Some(n)))
            }
            Cell::Arrow(_) | Cell::Bolt(_) => Some((Item { kind: ItemKind::Weapon, id, num: 1 }, Some(world.inventory.count(ItemKind::Weapon, id) as i64))),
        }
    };
    for (r, cells) in GRID.iter().enumerate() {
        for (c, &cell) in cells.iter().enumerate() {
            let b = format!("I02-00/button{r}_{c}");
            // Empty cells show only the frame's oval; an item stands on its plate.
            let Some((it, count)) = held(cell) else { continue };
            l.drb_at(v, &format!("{b}/icon_plate_0"), &xf, 1.0);
            if let (Some(i), Some(p)) = (opends::icons::icon_id(gp, it.kind, it.id, female), el(v, &format!("{b}/icon"))) {
                l.icons.push((i, xf.rect(p.rect), [1.0; 4]));
            }
            if let (Some(n), Some(t)) = (count, el(v, &format!("{b}/text_number"))) {
                l.drb_at(v, &format!("{b}/number_BG/icon_number_line"), &xf, 1.0);
                l.drb_text(t, &xf, o, &n.to_string());
            }
        }
    }
    // The selected slot and what it holds (an empty hand holds Fists, as in DS1).
    let at = m.at();
    let name = match (at, held(at)) {
        (_, Some((it, _))) => world.names.name(it.kind, it.id),
        (Cell::Slot(s), None) if slot_kind(s) == ItemKind::Weapon => world.names.name(ItemKind::Weapon, BARE[s]),
        _ => String::new(),
    };
    if let Some(t) = el(v, "I02-00/text_category") {
        l.drb_text(t, &xf, o, cell_name(at));
    }
    if let Some(t) = el(v, "I02-00/text_item-name") {
        l.drb_text(t, &xf, o, &name);
    }
    drb_status_column(l, world, class, &xf);
    if let Some(t) = el(v, "BG/text_key-guide") {
        let g = guide(&[(Btn::Dpad, "Select"), (Btn::A, "Enter"), (Btn::B, "Close"), (Btn::X, "Unequip Item"), (Btn::Y, "Toggle Status")]);
        l.text_box(&g, xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    true
}

/// The equipment screens' parchment, header (menu FMG 110001, 12000) and LB/RB icons.
fn drb_equip_header(l: &mut Layers, v: &[opends::drb::Placed<'static>], xf: &Xf) {
    let px = xf.px();
    for p in v.iter().filter(|p| p.path.starts_with("BG/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let Some(t) = el(v, "BG/I02-03/object2") {
        // The title box is narrower than "Equipment" in our font: it may run to the header rule.
        let (_, scale) = drb_font(t);
        let r = t.rect;
        l.text_box("Equipment", xf.rect([r[0], r[1], 818.0, r[3]]), px * scale, 0, MENU_TEXT);
    }
    if let Some(t) = el(v, "BG/text_help") {
        l.text_box("Select item to equip", xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
}

/// DS1's list of the items that fit the chosen slot (menu.drb I02's I02-02, five rows; a
/// PTDE screenshot): icon, name and figures per row, the worn one badged, the status column.
fn drb_equip_list(l: &mut Layers, world: &World, class: &str, female: bool, cell: opends::equip::Cell, ids: &[i64], sel: usize, view: u8, w: u32, h: u32) -> bool {
    use opends::equip::Cell;
    use opends::inventory::{Item, ItemKind};
    const ROWS: usize = 5;
    let v = drb_dialog("I02");
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    drb_equip_header(l, v, &xf);
    // The row rules only under the list; Toggle Display's pages have their own sheet.
    for p in v.iter().filter(|p| p.path.starts_with("I02-02/I02_frame30/") || view == 0 && p.path.starts_with("I02-02/data_list/i02_frame31/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    let first = opends::ui::Layout::scroll(ids.len(), sel, ROWS).next().unwrap_or(0);
    if let Some(bar) = el(v, "I02-02/scrollbar") {
        let n = ids.len().max(1) as f32;
        let r = bar.rect;
        let (len, share) = (r[3] - r[1], (ROWS as f32 / n).min(1.0));
        let top = r[1] + len * first as f32 / n;
        l.drb(bar, xf.rect([r[0], top, r[2], top + len * share]), 0.45);
    }
    let kind = match cell {
        Cell::Slot(s) => opends::equip::slot_kind(s),
        Cell::Quick(_) => ItemKind::Goods,
        Cell::Arrow(_) | Cell::Bolt(_) => ItemKind::Weapon,
    };
    let worn = world.held(cell);
    if let Some(&id) = ids.get(sel) {
        let it = Item { kind, id, num: 1 };
        match view {
            1 => drb_item_figures(l, v, &xf, world, it),
            2 => drb_item_text(l, v, &xf, world, it, "I02_sinple_BG1/"),
            _ => {}
        }
    }
    for (k, i) in opends::ui::Layout::scroll(ids.len(), sel, ROWS).enumerate() {
        drb_list_row(l, v, &xf, world, female, k, Item { kind, id: ids[i], num: 1 }, i == sel, view > 0);
        if ids[i] == worn {
            l.drb_at(v, &format!("I02-02/button{k}_0/icon_owner0"), &xf, 1.0);
        }
    }
    drb_status_column(l, world, class, &xf);
    if let Some(t) = el(v, "BG/text_key-guide") {
        let g = guide(&[(Btn::DpadUD, "Select"), (Btn::A, "Equip"), (Btn::B, "Back"), (Btn::X, "Toggle Display"), (Btn::Y, "Toggle Status")]);
        l.text_box(&g, xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    true
}

/// DS1's Purchase screen (menu.drb S00; part 3, 81:00-81:08): the inventory's parchment and
/// tabs under "Purchase", four rows of icon, name and figures (I02-02; greyed while the souls
/// don't cover the price), and S00-01's column: Souls and Equip Load, then each row's Required
/// souls (red when short) and how many are held. "Purchase for N souls?" in F05's box. Texts:
/// menu FMG 77 120010/122000/150000, 76 101040/101041, 80 30000, 78 30000.
fn drb_shop(l: &mut Layers, world: &World, female: bool, m: &opends::game::ShopMenu, w: u32, h: u32) -> bool {
    use opends::inventory::category;
    const ROWS: usize = 4;
    let v = drb_dialog("S00");
    if v.is_empty() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    let o = [0.0; 2];
    let souls = world.progress.souls;
    for p in v.iter().filter(|p| p.path.starts_with("BG/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let Some(t) = el(v, "BG/S00_category_name/object2") {
        l.drb_text(t, &xf, o, "Purchase");
    }
    if let Some(t) = el(v, "BG/text_help") {
        l.text_box("Select item to purchase", xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    // Tabs: the selected row's category lit, the empty ones blacked out (as the inventory).
    let cur = m.rows.get(m.sel).map_or(0, |r| category(r.item.kind, r.item.id));
    for c in 0..8 {
        l.drb_at(v, &format!("I02-02/tab_select/ItemIcon0_{c}"), &xf, 1.0);
        if c == cur {
            if let Some(s) = l.sprites.last_mut() {
                s.3 = [0.71, 0.47, 0.33, 1.0];
            }
        }
        if !m.rows.iter().any(|r| category(r.item.kind, r.item.id) == c) {
            l.drb_at(v, &format!("I02-02/tab_select/blackout0_{c}"), &xf, 1.0);
        }
    }
    if let (Some(cursor), Some(base), Some(slot)) = (el(v, "I02-02/tab_select/tab_cursor/I01_tab_cursor"), el(v, "I02-02/tab_select/tab_cursor0_0"), el(v, &format!("I02-02/tab_select/tab_cursor0_{cur}"))) {
        let (dx, dy) = (slot.rect[0] - base.rect[0], slot.rect[1] - base.rect[1]);
        let r = cursor.rect;
        l.drb(cursor, xf.rect([r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy]), 1.0);
    }
    for p in v.iter().filter(|p| p.path.starts_with("I02-02/I01_frame_small/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    for p in ["I02-02/Equip_line1", "I02-02/Equip_line2"] {
        l.drb_at(v, p, &xf, 1.0);
    }
    for k in 0..3 {
        l.drb_at(v, &format!("I02-02/data_list/I01_frame_small_line/decoration_line{k}"), &xf, 1.0);
    }
    let first = opends::ui::Layout::scroll(m.rows.len(), m.sel, ROWS).next().unwrap_or(0);
    if let Some(bar) = el(v, "I02-02/scrollbar") {
        let n = m.rows.len().max(1) as f32;
        let r = bar.rect;
        let (len, share) = (r[3] - r[1], (ROWS as f32 / n).min(1.0));
        let top = r[1] + len * first as f32 / n;
        l.drb(bar, xf.rect([r[0], top, r[2], top + len * share]), 0.45);
    }
    // The column: Souls and Equip Load.
    let col = "S00-01/";
    for (icon, label, value, text, val) in [("icon_14", "text_param_soul", "text_soul", "Souls", souls.to_string()), ("icon_0", "text_param_weight", "text_weight", "Equip Load", format!("{:.1}", world.load[0]))] {
        l.drb_at(v, &format!("{col}{icon}"), &xf, 1.0);
        if let Some(t) = el(v, &format!("{col}{label}")) {
            l.drb_text(t, &xf, o, text);
        }
        if let Some(t) = el(v, &format!("{col}{value}")) {
            l.drb_text(t, &xf, o, &val);
        }
    }
    for (k, i) in opends::ui::Layout::scroll(m.rows.len(), m.sel, ROWS).enumerate() {
        let r = &m.rows[i];
        // No count on the icons: DS1's Firebomb row (part 3, 24:27) shows its 6 only as "Held".
        drb_list_row(l, v, &xf, world, female, k, opends::inventory::Item { num: 0, ..r.item }, i == m.sel, false);
        let short = r.price > souls;
        if let Some(g) = el(v, &format!("I02-02/data_list/list{k}/grayout")).filter(|_| short) {
            // DS1 dims the row's text and icon (part 3, 81:03: Bastard Sword, Pike), where the
            // layout's grey rect would lift the dark parchment.
            l.sprites.push((usize::MAX, xf.rect(g.rect), [0.0; 4], [0.0, 0.0, 0.0, 0.6], false, 0));
        }
        let bg = if k == 0 { "BG".to_string() } else { format!("BG{k}") };
        l.drb_at(v, &format!("{col}shop_data_list/S06_list_cost_bg_long/{bg}"), &xf, 1.0);
        let b = format!("{col}shop_data_list/button{k}_0/");
        l.drb_at(v, &format!("{b}icon_0"), &xf, 1.0);
        if let Some(t) = el(v, &format!("{b}text_price")) {
            l.drb_text(t, &xf, o, "Required souls");
        }
        if let Some(t) = el(v, &format!("{b}text_param_price")) {
            let (align, scale) = drb_font(t);
            l.text_box(&r.price.to_string(), xf.rect(t.rect), px * scale, align, if short { [0.85, 0.12, 0.08, 1.0] } else { MENU_TEXT });
        }
        if let Some(t) = el(v, &format!("{b}text_item")) {
            l.drb_text(t, &xf, o, "Held");
        }
        if let Some(t) = el(v, &format!("{b}text_param_item")) {
            l.drb_text(t, &xf, o, &world.inventory.count(r.item.kind, r.item.id).to_string());
        }
    }
    if let Some(t) = el(v, "BG/text_key-guide") {
        let g = guide(&[(Btn::DpadUD, "Select"), (Btn::A, "Purchase"), (Btn::B, "Close")]);
        l.text_box(&g, xf.rect(t.rect), px * 0.9, 0, MENU_TEXT);
    }
    if let (Some(a), Some(r)) = (m.ask, m.rows.get(m.sel)) {
        let mut q = Layers::default();
        let ask = format!("Purchase for {} souls?", r.price * m.qty);
        match opends::inventory::shop_digits(r.item) {
            Some(d) => drb_number_box(&mut q, &xf, &ask, &format!("{:0d$}", m.qty), a),
            None => drb_question(&mut q, &xf, &ask, ["OK", "CANCEL"], a),
        }
        l.over = Some(Box::new(q));
    } else if let Some(n) = m.note {
        let mut q = Layers::default();
        drb_notice(&mut q, &xf, n);
        l.over = Some(Box::new(q));
    }
    true
}

/// Souls, humanity and prompts, plus the inventory, shop, equipment and level-up menus in
/// DS1's layout. `female` picks the armour icons.
fn progress_rects(world: &World, class: i32, female: bool, w: u32, h: u32) -> Layers {
    use opends::inventory::{category, Item, CATEGORIES};
    use opends::ui::MenuFrame;
    let mut l = Layers::default();
    if world.hero.is_none() {
        return l;
    }
    let ui = opends::ui::Layout::new(w, h);
    let (wf, hf, px, cw, lh) = (ui.w, ui.h, ui.px, ui.cw, ui.lh);
    let white = MENU_TEXT;
    if GOD.load(std::sync::atomic::Ordering::Relaxed) {
        let s = "God mode (F1)";
        l.text(s, (wf - tw(s, px * 0.8) - cw).round(), (lh * 0.4).round(), px * 0.8, MENU_DIM);
    }
    if let Some((s, _)) = DEV_NOTE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|n| n.1.elapsed().as_secs_f32() < DEV_NOTE_SECS) {
        l.text(s, (wf - tw(s, px * 0.8) - cw).round(), (lh * 1.3).round(), px * 0.8, MENU_DIM);
    }
    // Dev fast travel (F5): a window of the bonfire list around the selected row.
    if let (Some(sel), Some(spots)) = (world.travel_menu, TRAVEL_SPOTS.get()) {
        const ROWS: usize = 16;
        let first = sel.saturating_sub(ROWS / 2).min(spots.len().saturating_sub(ROWS));
        let x = (wf * 0.3).round();
        let mut y = (hf * 0.1).round();
        let title = format!("Fast travel (F5)   {}/{}", sel + 1, spots.len());
        l.boxed(&title, x, y, px, MENU_TEXT, 0.75);
        y += (lh * 1.5).round();
        for (k, b) in spots.iter().enumerate().skip(first).take(ROWS) {
            let s = format!("{} {}   {}", if k == sel { ">" } else { " " }, b.name, &b.map[..6]);
            l.boxed(&s, x, y, px, if k == sel { MENU_TEXT } else { MENU_DIM }, 0.6);
            y += lh.round();
        }
        let g = format!("{}: travel   Esc: close", action_key());
        l.boxed(&g, x, y + (lh * 0.5).round(), px * 0.85, MENU_DIM, 0.6);
    }
    let p = &world.progress;
    let mut boxed = |s: &str, x: f32, y: f32, col: [f32; 4]| {
        let s = clip_w(s, wf * 0.95, px);
        let x = ui.keep_in(x, tw(&s, px)).round();
        l.boxed(&s, x, y, px, col, 0.55);
    };
    let souls = format!("{}", p.souls);
    if !menu_open(world) && hud_layout().is_empty() {
        boxed(&souls, wf - tw(&souls, px) - cw, hf - lh * 1.5, white);
    }
    if p.humanity > 0 && !menu_open(world) && hud_layout().is_empty() {
        // Bottom right above the souls: the quick-slot cross holds the bottom left.
        let s = format!("Humanity {}", p.humanity);
        boxed(&s, wf - tw(&s, px) - cw, hf - lh * 2.7, white);
    }
    if world.bloodstain_prompt() {
        let s = &format!("{}: Retrieve souls", action_key());
        boxed(s, (wf - tw(s, px)) / 2.0, hf * 0.7, white);
    }
    if !hud_hidden(world) {
        drb_souls(&mut l, p.souls as i64, w, h);
    }
    let icon = |it: &Item| opends::icons::icon_id(&world.params, it.kind, it.id, female);
    let detail_bottom = |f: &MenuFrame| f.detail[3] - f.border - f.pad;
    // The name boxes (status column, Level Up) show the character's name; test starts and
    // saves from before name entry have none, and show the class.
    let class_name = if p.name.is_empty() { opends::character::CLASSES.get((class - opends::title::FIRST_CLASS) as usize).copied().unwrap_or("") } else { p.name.as_str() };
    if let Some(sel) = world.item_menu.filter(|&sel| !drb_inventory(&mut l, world, class_name, female, sel, w, h)) {
        let f = MenuFrame::new(&ui, true, true);
        let items = &world.inventory.items;
        menu_frame(&mut l, &ui, &f, "Inventory", "Q/A use   roll close", items.len(), sel);
        // Category tabs: the selected item's category is lit, empty ones are greyed.
        let tabs = f.tabs.unwrap();
        let tab_w = (tabs[2] - tabs[0]) / CATEGORIES.len() as f32;
        let current = items.get(sel).map(|it| category(it.kind, it.id));
        const SHORT: [&str; 8] = ["Item", "Mat", "Key", "Spell", "Weap", "Ammo", "Armor", "Ring"];
        for (c, (name, short)) in CATEGORIES.iter().zip(SHORT).enumerate() {
            let r = [(tabs[0] + c as f32 * tab_w).round(), tabs[1], (tabs[0] + (c + 1) as f32 * tab_w).round() - px, tabs[3]];
            let room = r[2] - r[0] - 2.0 * px;
            let s = clip_w(if tw(name, px) <= room { name } else { short }, room, px);
            let any = items.iter().any(|it| category(it.kind, it.id) == c);
            let on = current == Some(c);
            if hud_layout().is_empty() {
                l.panel(r, f.border, if on { MENU_EDGE } else { MENU_EDGE_DIM }, if on { MENU_SEL } else { MENU_PANEL });
            } else if on {
                l.drb_fit("cursor01", r, 1.0);
            }
            let x = ((r[0] + r[2]) / 2.0 - tw(&s, px) / 2.0).round();
            l.text(&s, x, ((r[1] + r[3]) / 2.0 - opends::font::HEIGHT * px / 2.0).round(), px, if on { MENU_TITLE } else if any { MENU_TEXT } else { MENU_GREY });
        }
        let mut rows: Vec<MenuRow> = items.iter().map(|it| MenuRow { icon: icon(it), label: world.names.name(it.kind, it.id), right: if it.num > 1 { it.num.to_string() } else { String::new() }, col: white }).collect();
        if rows.is_empty() {
            rows.push(MenuRow::text("(empty)".into()));
        }
        menu_list(&mut l, &ui, &f, &rows, Some(sel));
        if let Some(it) = items.get(sel) {
            item_detail(&mut l, &ui, &f, world, female, Some(it), &item_stats(world, it), detail_bottom(&f));
        }
    }
    if let Some(m) = world.shop.as_ref().filter(|m| !drb_shop(&mut l, world, female, m, w, h)) {
        let f = MenuFrame::new(&ui, false, true);
        let footer = m.note.unwrap_or("Q/A buy   roll leave");
        menu_frame(&mut l, &ui, &f, &format!("Shop      Souls {}", p.souls), footer, m.rows.len(), m.sel);
        let mut rows: Vec<MenuRow> = m.rows.iter().map(|r| MenuRow { icon: icon(&r.item), label: opends::inventory::describe(&world.names, &[r.item]), right: r.price.to_string(), col: if r.price > p.souls { MENU_GREY } else { white } }).collect();
        if rows.is_empty() {
            rows.push(MenuRow::text("(nothing for sale)".into()));
        }
        menu_list(&mut l, &ui, &f, &rows, Some(m.sel));
        if let Some(r) = m.rows.get(m.sel) {
            let mut extra = vec![format!("Price {}", r.price)];
            extra.extend(item_stats(world, &Item { num: 0, ..r.item }).into_iter().filter(|s| !s.starts_with("Held")));
            extra.push(format!("Held {}", world.inventory.count(r.item.kind, r.item.id)));
            item_detail(&mut l, &ui, &f, world, female, Some(&r.item), &extra, detail_bottom(&f));
        }
    }
    // DS1's grid and item list (the plain list stays as the fallback without menu.drb).
    let drawn = world.equip_menu.as_ref().is_some_and(|m| match &m.pick {
        None => drb_equipment(&mut l, world, class_name, female, m, w, h),
        Some((ids, sel)) => drb_equip_list(&mut l, world, class_name, female, m.at(), ids, *sel, m.view, w, h),
    });
    if let Some(m) = world.equip_menu.as_ref().filter(|_| !drawn) {
        use opends::equip::{is_bare, slot_kind, SLOT_NAMES};
        let f = MenuFrame::new(&ui, false, true);
        let s = opends::equip::stats(&world.params, &world.equipment);
        let pct = world.load[0] / world.load[1].max(1e-3) * 100.0;
        let roll = ["Fast roll", "Mid roll", "Fat roll", "Overloaded"][opends::equip::roll_tier(pct / 100.0)];
        let stats = [
            (format!("Phys def {}   Poise {}", s.def_phys as i64, s.poise as i64), white),
            (format!("Mag {} Fire {} Ltn {}", s.def_elem[0] as i64, s.def_elem[1] as i64, s.def_elem[2] as i64), white),
            (format!("Load {:.1}/{:.1} {pct:.0}%", world.load[0], world.load[1]), white),
            (roll.to_string(), if pct > 100.0 { [0.9, 0.35, 0.3, 1.0] } else { MENU_DIM }),
        ];
        let item = |slot: usize, id: i64| (!is_bare(slot, id) && id >= 0).then_some(Item { kind: slot_kind(slot), id, num: 1 });
        let name = |it: &Option<Item>| it.map_or("-".to_string(), |it| world.names.name(it.kind, it.id));
        let (title, footer, rows, sel, shown) = match &m.pick {
            None => {
                let order = opends::equip::MENU_ORDER;
                let rows: Vec<MenuRow> = order.iter().map(|&slot| {
                    let it = item(slot, world.equipment.ids[slot]);
                    MenuRow { icon: it.as_ref().and_then(icon), label: name(&it), right: SLOT_NAMES[slot].to_string(), col: white }
                }).collect();
                let at = order.iter().position(|&s| s == m.slot).unwrap_or(0);
                ("Equipment".to_string(), "Q/A choose   roll close", rows, at, item(m.slot, world.equipment.ids[m.slot]))
            }
            Some((ids, sel)) => {
                let rows: Vec<MenuRow> = ids.iter().map(|&id| {
                    let it = item(m.slot, id);
                    MenuRow { icon: it.as_ref().and_then(icon), label: if id < 0 { "(take off)".into() } else { name(&it) }, right: String::new(), col: white }
                }).collect();
                (format!("Equipment - {}", SLOT_NAMES[m.slot]), "Q/A equip   roll back", rows, *sel, ids.get(*sel).and_then(|&id| item(m.slot, id)))
            }
        };
        menu_frame(&mut l, &ui, &f, &title, footer, rows.len(), sel);
        menu_list(&mut l, &ui, &f, &rows, Some(sel));
        let bottom = detail_footer(&mut l, &ui, &f, &stats);
        let extra = shown.map(|it| item_stats(world, &it)).unwrap_or_default();
        item_detail(&mut l, &ui, &f, world, female, shown.as_ref(), &extra, bottom);
    }
    if let Some(sel) = world.attune_menu {
        drb_attune(&mut l, world, class_name, female, sel, w, h);
    }
    if let Some(m) = world.level_menu.as_ref().filter(|m| !drb_level_up(&mut l, world, class_name, m, w, h)) {
        let f = MenuFrame::new(&ui, false, false);
        let rows: Vec<MenuRow> = opends::progress::ATTR_NAMES
            .iter()
            .zip(p.attrs)
            .map(|(n, a)| MenuRow { icon: None, label: n.to_string(), right: a.to_string(), col: white })
            .chain(std::iter::once(MenuRow::text("ACCEPT".into())))
            .collect();
        menu_frame(&mut l, &ui, &f, "Level Up", "Q/A raise   roll leave", rows.len(), m.sel);
        menu_list(&mut l, &ui, &f, &rows, Some(m.sel));
        let can = p.souls >= p.next_cost();
        let (hp, stamina) = world.hero.as_ref().map_or((0.0, 0.0), |(_, h)| (h.max_hp, h.max_stamina));
        let lines = [
            (format!("Level {}", p.level), MENU_TITLE),
            (format!("Souls {}", p.souls), white),
            (format!("Needed {}", p.next_cost()), if can { white } else { [0.9, 0.35, 0.3, 1.0] }),
            (String::new(), white),
            (format!("HP {}", hp as i64), white),
            (format!("Stamina {}", stamina as i64), white),
            (format!("Equip load {:.1}", world.load[1]), white),
        ];
        let inset = f.border + f.pad;
        for (n, (s, col)) in lines.iter().enumerate() {
            l.line(s, f.detail[0] + inset, f.detail[1] + inset + n as f32 * lh, inner_w(&f, f.detail), px, *col);
        }
    }
    let drawn = |l: &mut Layers, m: &opends::game::StartMenu| match m.page {
        opends::game::StartPage::Top => drb_start_menu(l, m.sel, w, h),
        opends::game::StartPage::Status => drb_status_screen(l, world, class_name, w, h),
        _ => false,
    };
    if let Some(m) = world.start_menu.filter(|m| !drawn(&mut l, m)) {
        use opends::actor::GESTURE_CLIPS;
        use opends::game::{StartPage, START_ENTRIES, SYSTEM_ENTRIES};
        let f = MenuFrame::new(&ui, false, false);
        let texts = |v: Vec<String>| v.into_iter().map(MenuRow::text).collect::<Vec<_>>();
        let (title, footer, rows, sel) = match m.page {
            StartPage::Top => ("Menu", "Q/A choose   roll close", texts(START_ENTRIES.iter().map(|s| s.to_string()).collect()), Some(m.sel)),
            StartPage::Gestures(g) => ("Gestures", "Q/A perform   roll / G close", texts(world.known_gestures().into_iter().map(|k| GESTURE_CLIPS[k].0.to_string()).collect()), Some(g)),
            StartPage::Status => ("Status", "roll back", opends::progress::ATTR_NAMES.iter().zip(p.attrs).map(|(n, a)| MenuRow { icon: None, label: n.to_string(), right: a.to_string(), col: white }).collect(), None),
            StartPage::System(s) => ("System", "Q/A choose   roll back", texts(SYSTEM_ENTRIES.iter().map(|s| s.to_string()).collect()), Some(s)),
        };
        menu_frame(&mut l, &ui, &f, title, footer, rows.len(), sel.unwrap_or(0));
        menu_list(&mut l, &ui, &f, &rows, sel);
        let (hp, stamina) = world.hero.as_ref().map_or((0.0, 0.0), |(_, h)| (h.max_hp, h.max_stamina));
        let lines = [
            (format!("Level {}", p.level), MENU_TITLE),
            (format!("Souls {}", p.souls), white),
            (format!("Humanity {}", p.humanity), white),
            (String::new(), white),
            (format!("HP {}", hp as i64), white),
            (format!("Stamina {}", stamina as i64), white),
            (format!("Equip load {:.1}/{:.1}", world.load[0], world.load[1]), white),
        ];
        let inset = f.border + f.pad;
        for (n, (s, col)) in lines.iter().enumerate() {
            l.line(s, f.detail[0] + inset, f.detail[1] + inset + n as f32 * lh, inner_w(&f, f.detail), px, *col);
        }
    }
    l
}

/// DS1's question from a talk script (`c1_17`: Oscar's "What is your decision?" with YES and NO
/// side by side, part 1 at 8:20): menu.drb F05-00 as it is laid out, a band near the bottom
/// (331..949 x 562..663) with the question on top and the ink cursor on the chosen answer. A
/// lone OK stands in the middle.
fn drb_talk_question(l: &mut Layers, question: &str, answers: &[String], sel: usize, w: u32, h: u32) -> bool {
    let v = drb_dialog("F05-00");
    let (Some(bg), Some(q), Some(b0), Some(b1), Some(t0), Some(t1)) = (el(v, "R03_bg_2line/R03_BG_0"), el(v, "text_question"), el(v, "cursor_button0_0"), el(v, "cursor_button0_1"), el(v, "text_ok"), el(v, "text_cancel")) else {
        return false;
    };
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    l.drb(bg, xf.rect(bg.rect), 1.0);
    if let Some(n) = el(v, "R03_note_line") {
        l.drb(n, xf.rect(n.rect), 1.0);
    }
    let mid = |r: [f32; 4]| {
        let (c, half) = ((b0.rect[0] + b1.rect[2]) / 2.0, (r[2] - r[0]) / 2.0);
        [c - half, r[1], c + half, r[3]]
    };
    let slots: Vec<([f32; 4], [f32; 4])> = if answers.len() == 1 { vec![(mid(b0.rect), mid(t0.rect))] } else { vec![(b0.rect, t0.rect), (b1.rect, t1.rect)] };
    if let (Some(ink), Some((b, _))) = (el(v, "cursor/cursor_ink_0_0"), slots.get(sel.min(slots.len() - 1))) {
        l.drb(ink, xf.rect(*b), 1.0);
    }
    l.text_box(question, xf.rect(q.rect), px, 1, MENU_TEXT);
    for ((_, t), s) in slots.iter().zip(answers) {
        l.text_box(s, xf.rect(*t), px, 1, MENU_TEXT);
    }
    true
}

/// DS1's talk subtitle scale at 720 lines: the talk font (talkfont24) drawn 1.2x, fitted to the
/// ten word edges of Oscar's "...In thine exodus from the Undead Asylum, maketh pilgrimage to"
/// in part 1 (8:33; 1.4 px RMS at 1280x720, with [`opends::ccm::Glyph::step`]'s spacing).
const SUBTITLE_SCALE: f32 = 1.2;
/// Its lines' pitch and the last line's middle (720 units): the text sits on the foot of
/// F04-00's box, one line where the last of two goes (part 1, 8:40-8:58).
const SUBTITLE_PITCH: f32 = 52.0;
const SUBTITLE_FOOT: f32 = 646.5;

/// DS1's talk subtitle (menu.drb F04-00): the dark gradient up from the foot of the screen and
/// the line centred in the talk font, wrapped to the box (960 wide), its last line on the
/// box's foot. False without the layout or the talk font.
fn drb_subtitle(l: &mut Layers, s: &str, w: u32, h: u32) -> bool {
    let v = drb_dialog("F04");
    let (Some(bg), Some(t)) = (el(v, "F04-00/BG_gra"), el(v, "F04-00/text_message")) else { return false };
    if face(Face::Talk).is_none() {
        return false;
    }
    // On the screen's foot at any shape, as the band (F03): the gradient reaches the bottom.
    let xf = Xf::new(w, h, Anchor::Bottom);
    l.drb(bg, xf.rect(bg.rect), 1.0);
    let r = xf.rect(t.rect);
    let px = xf.px() * SUBTITLE_SCALE;
    let lines = wrap_w(Face::Talk, s, r[2] - r[0], px);
    let n = lines.len();
    for (i, line) in lines.iter().enumerate() {
        let mid = xf.rect([0.0, SUBTITLE_FOOT - (n - 1 - i) as f32 * SUBTITLE_PITCH, 0.0, 0.0])[1];
        let x = ((r[0] + r[2] - tw_in(Face::Talk, line, px)) / 2.0).round();
        l.text_in(Face::Talk, line, x, (mid - opends::font::HEIGHT * px / 2.0).round(), px, [1.0; 4]);
    }
    true
}

/// HUD for the talk prompt, subtitles (in the game's subtitle font) and talk menu.
/// `band_free`: no item box or event message holds DS1's band, so the talk prompt may.
fn talk_rects(l: &mut Layers, ui: &opends::talk::Dialogue, band_free: bool, w: u32, h: u32) {
    let lay = opends::ui::Layout::new(w, h);
    let (wf, hf, px, lh) = (lay.w, lay.h, lay.px, lay.lh);
    let white = [0.92, 0.9, 0.85, 1.0];
    // A script's question: its text and answers in DS1's dialog band, no subtitle under it.
    if let (true, Some((items, sel))) = (ui.question, &ui.menu) {
        if drb_talk_question(l, ui.subtitle.as_deref().unwrap_or(""), items, *sel, w, h) {
            return;
        }
    }
    if let Some(s) = ui.subtitle.as_ref().filter(|s| !drb_subtitle(l, s, w, h)) {
        let lines = wrap_w(Face::Talk, s, wf * 0.8, px);
        let top = hf - 70.0 * px / 2.0 - lines.len() as f32 * lh;
        let widest = lines.iter().map(|s| tw_in(Face::Talk, s, px)).fold(0.0, f32::max);
        // DS1's subtitle font is outlined and needs no box; the bitmap font does.
        if face(Face::Talk).is_none() {
            l.above.push(([(wf - widest) / 2.0 - 3.0 * px, top - 2.0 * px, (wf + widest) / 2.0 + 3.0 * px, top + lines.len() as f32 * lh], [0.0, 0.0, 0.0, 0.55]));
        }
        for (i, s) in lines.iter().enumerate() {
            l.text_in(Face::Talk, s, ((wf - tw_in(Face::Talk, s, px)) / 2.0).round(), top + i as f32 * lh, px, white);
        }
    }
    let drb_menu = ui.menu.as_ref().is_some_and(|(items, sel)| drb_talk_menu(l, items, *sel, w, h));
    if drb_menu {
    } else if let Some((items, sel)) = &ui.menu {
        let items: Vec<String> = items.iter().map(|s| clip_w(s, wf * 0.6, px)).collect();
        let marker = tw("> ", px);
        let width = items.iter().map(|s| tw(s, px)).fold(4.0 * lay.cw, f32::max) + marker;
        let (x, y) = (lay.keep_in(wf * 0.62, width).round(), hf * 0.35);
        l.above.push(([x - 4.0 * px, y - 4.0 * px, x + width + 4.0 * px, y + items.len() as f32 * lh + 2.0 * px], [0.0, 0.0, 0.0, 0.7]));
        for (i, s) in items.iter().enumerate() {
            let on = i == *sel;
            let col = if on { [1.0, 0.85, 0.4, 1.0] } else { white };
            if on {
                l.text(">", x, y + i as f32 * lh, px, col);
            }
            l.text(s, x + marker, y + i as f32 * lh, px, col);
        }
    } else if ui.prompt && ui.subtitle.is_none() && band_free {
        // DS1's band, as for the other actions ("(A):Talk", part 1 8:00).
        let s = &action_guide("Talk");
        if !drb_band(l, s, w, h) {
            l.boxed(s, ((wf - tw(s, px)) / 2.0).round(), hf * 0.7, px, white, 0.6);
        }
    }
}

/// Talk-relevant state of every NPC that has a talk script id.
fn talk_npcs(world: &World) -> Vec<opends::talk::TalkNpc> {
    world
        .npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| n.stats.talk_id > 0)
        .map(|(i, n)| opends::talk::TalkNpc {
            index: i,
            talk_id: n.stats.talk_id as i32,
            pos: n.pos,
            facing: n.facing,
            hostile: n.stats.hostile,
            attacked: n.hit_by > 0,
            hp_pct: n.stats.hp / n.stats.max_hp.max(1.0) * 100.0,
            dead: n.dead(),
        })
        .collect()
}

/// The hero's starting loadout (with the Estus Flask model).
fn hero_loadout(vfs: &Vfs, gp: &GameParams, class: i32) -> opends::Result<opends::character::Loadout> {
    resolve_loadout_gp(vfs, gp, class).map(|l| opends::character::Loadout { flask: true, ..l })
}

/// Character models loaded ahead (on the prefetch thread), by [`model_key`]: the model and
/// its motion groups, or `None` when it failed to load. [`HERO_KEY`] holds the hero.
type Models = HashMap<String, Option<(Character, Vec<u32>)>>;
const HERO_KEY: &str = "hero";

/// Models are shared; human NPCs (c0000) are assembled per CharaInitParam row.
fn model_key(s: &EnemySpawn) -> String {
    if s.model == "c0000" { format!("c0000:{}", s.data.chara_init_id) } else { s.model.clone() }
}

/// The `max` placed enemies nearest `at`, nearest first.
fn nearest_spawns(scene: &Scene, at: [f32; 3], max: usize) -> Vec<&EnemySpawn> {
    let mut spawns: Vec<&EnemySpawn> = scene.enemies.iter().collect();
    let d2 = |p: [f32; 3]| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>();
    spawns.sort_by(|a, b| d2(a.pos).total_cmp(&d2(b.pos)));
    spawns.truncate(max);
    spawns
}

/// A placed enemy's model and motion groups (human NPCs: from their CharaInitParam loadout).
fn load_model(vfs: &Vfs, gp: &GameParams, lib: &Library, args: &Args, s: &EnemySpawn) -> Option<(Character, Vec<u32>)> {
    let loaded = if s.model == "c0000" {
        opends::character::npc_loadout(vfs, gp, s.data.chara_init_id as i32).and_then(|l| Character::load_player(vfs, &l, lib, args.chr_tex).map(|c| (c, l.motion_groups)))
    } else {
        Character::load_chr(vfs, &s.model, lib, args.chr_tex).map(|c| (c, Vec::new()))
    };
    match loaded {
        Ok(m) => Some(m),
        Err(e) => {
            logln!("{} model {}: {e}", s.name, s.model);
            None
        }
    }
}

/// Loads the hero, then the map's enemies and human NPCs (nearest `max` to the spawn).
/// Models already in `models` (prefetched) are taken from there; the rest load here.
fn load_characters(vfs: &Vfs, scene: &Scene, args: &Args, lib: &Library, gp: GameParams, models: &mut Models) -> (Vec<Character>, World) {
    let t0 = Instant::now();
    let mut chars = Vec::new();
    let mut world = World::new(GameParams::default(), args.anim_dist);
    let facing = scene.spawn_yaw + std::f32::consts::PI;
    world.spawn = (scene.spawn, facing);
    if !args.first_person && args.class > 0 {
        let player = hero_loadout(vfs, &gp, args.class).and_then(|l| match models.remove(HERO_KEY) {
            Some(Some((c, _))) => Ok((l, c)),
            _ => Character::load_player(vfs, &l, lib, args.chr_tex).map(|c| (l, c)),
        });
        match player {
            Ok((l, mut c)) => {
                let (clips, two) = Clips::grips(&mut c, &l);
                world.cam_yaw = facing;
                let mut hero = Hero::new(scene.spawn, facing, clips);
                hero.female = l.female;
                hero.other_grip = two.map(Box::new);
                hero.ladders = scene.ladders.clone();
                if let Some(heal) = gp.estus_heal(0) {
                    hero.estus.heal = heal;
                }
                logln!("Estus +0 heals {} HP", hero.estus.heal);
                let mut progress = opends::progress::Progress::from_class(&gp, args.class as i64).unwrap_or_default();
                progress.name = args.name.clone();
                hero.max_hp = progress.max_hp();
                hero.hp = hero.max_hp;
                hero.max_stamina = progress.max_stamina();
                hero.stamina = hero.max_stamina;
                logln!("hero progress: SL {} attrs {:?}", progress.level, progress.attrs);
                world.progress = progress;
                // Class gear: equipped and owned. Defence, guard, poise, resistances, weapon,
                // attack cost and roll follow from it once the params are in (apply_equipment).
                // The class's goods (Darksign, spells, the Thief's key) and the gift come too; the
                // gift's ring is worn if a ring slot is free.
                // A new game in the Asylum starts as DS1's does (CharaInitParam 2000 + class: the
                // class's armour and the Straight Sword Hilt; its weapons lie on a corpse past the
                // Asylum Demon; no Estus Flask until Oscar). Testing starts elsewhere (`--at`, or
                // `--map` past the Asylum) keep the class's full kit and the flask.
                let asylum_start = args.at.is_none() && args.map == opends::title::NEW_GAME_MAP && (3000..3010).contains(&args.class);
                let kit = if asylum_start { args.class as i64 - 1000 } else { args.class as i64 };
                if asylum_start {
                    hero.estus.max = 0;
                    hero.estus.charges = 0;
                }
                world.class = args.class;
                world.equipment = opends::equip::Equipment::from_class(&gp, kit);
                let mut goods = opends::inventory::init_goods(&gp, kit);
                goods.extend(opends::inventory::init_goods(&gp, args.gift as i64));
                goods.extend(world.equipment.add_init(&gp, args.gift as i64));
                // Arrows and bolts with their counts (`--at` with the Hunter: 30 Standard Arrows).
                let ammo = opends::equip::init_ammo(&gp, kit).into_iter().filter(|&(id, _)| id > 0).map(|(id, num)| opends::inventory::Item { kind: opends::inventory::ItemKind::Weapon, id, num });
                for it in world.equipment.items().into_iter().chain(ammo).chain(goods) {
                    world.inventory.add(it);
                }
                // Light attack stamina from the weapon's BehaviorParam_PC (first swing's judge).
                world.attack_judge = opends::game::attack_judge(&hero.clips, &c);
                world.heavy_judge = opends::game::heavy_judge(&hero.clips, &c);
                world.hero = Some((chars.len(), hero));
                eprintln!("Hero: {} ({} parts, {} clips)", opends::character::CLASSES.get((args.class - 3000) as usize).unwrap_or(&"?"), c.parts.len(), c.anims.len());
                chars.push(c);
            }
            Err(e) => eprintln!("Player character unavailable ({e}); using first-person camera"),
        }
    }
    let spawns = nearest_spawns(scene, scene.spawn, args.max_enemies);
    let mut by_model: HashMap<String, Option<usize>> = HashMap::new();
    let mut groups_of: HashMap<usize, Vec<u32>> = HashMap::new();
    let (mut skipped, mut humans) = (0, 0);
    for (i, s) in spawns.iter().enumerate() {
        let human = s.model == "c0000";
        let key = model_key(s);
        let ci = *by_model.entry(key.clone()).or_insert_with(|| {
            let (c, g) = models.remove(&key).unwrap_or_else(|| load_model(vfs, &gp, lib, args, s))?;
            chars.push(c);
            groups_of.insert(chars.len() - 1, g);
            Some(chars.len() - 1)
        });
        let Some(ci) = ci else {
            skipped += 1;
            continue;
        };
        humans += human as usize;
        let mut stats = combat::npc_stats(&gp, s.data.npc_param_id as i64, s.data.talk_id as i64, s.data.chara_init_id as i64);
        combat::apply_think(&gp, s.data.think_id as i64, &mut stats);
        let mut groups = groups_of.get(&ci).cloned().unwrap_or_default();
        if groups.is_empty() {
            if stats.anim_offset >= 10000 {
                groups.push((stats.anim_offset / 10000) as u32);
            }
            groups.push(0);
        }
        let mut npc = Npc::new(ci, &mut chars[ci], &s.name, s.pos, s.yaw, i as f32 * 0.37, stats, &groups);
        npc.entity = s.entity_id;
        if human {
            npc.make_human(&mut chars[ci], &groups, opends::actor::human_kit(&gp, s.data.chara_init_id as i64), &gp);
        }
        npc.apply_resident(&gp);
        if s.data.init_anim > 0 {
            match chars[ci].anims.find(&groups, s.data.init_anim as u32) {
                Some(c) => npc.set_start_pose(c),
                None => opends::logln!("{}: no start pose clip {}", s.name, s.data.init_anim),
            }
        }
        if i < 8 || human {
            logln!(
                "npc #{} {} ({}) at {:?}: hp {} def {} hostile {} variation {} attacks {} groups {:?} think {} eye {}m/{:.0}deg ear {}m battle {}m leash {}",
                world.npcs.len(),
                s.name,
                s.model,
                s.pos,
                npc.stats.max_hp,
                npc.stats.def_phys,
                npc.stats.hostile,
                npc.stats.variation,
                npc.clips.attacks.len(),
                groups,
                s.data.think_id,
                npc.stats.eye_dist,
                npc.stats.eye_ang.to_degrees(),
                npc.stats.ear_dist,
                npc.stats.battle_start,
                npc.stats.leash
            );
        }
        world.add_npc(npc, &chars[ci]);
    }
    world.params = gp;
    world.names = opends::inventory::ItemNames::load(&vfs);
    if world.hero.is_some() {
        world.apply_equipment();
        if let Some((_, h)) = &world.hero {
            logln!("hero stats: hp {} def {} stamina {} weapon {} attack cost {} guard {:?} poise {} resist {:?} load {:?}", h.max_hp, h.def, h.max_stamina, world.weapon, h.attack_cost, h.guard, h.max_poise, h.effects.resist, world.load);
        }
    }
    eprintln!(
        "Characters: {} NPCs placed ({humans} human; {} in map, {} models, {skipped} skipped) in {:.1}s",
        world.npcs.len(),
        scene.enemies.len(),
        by_model.len(),
        t0.elapsed().as_secs_f32()
    );
    (chars, world)
}

/// A cutscene in progress (`remo`): the playback and which loaded character plays each cast
/// member (the hero is `c0000_0000`, map NPCs by MSB name, others such as the Asylum's crow
/// are loaded for it).
struct Cutscene {
    pb: opends::remo::Playback,
    cast: Vec<(String, usize)>,
    /// The scene's sound bank (`frpg_p180101`) and the voices it started.
    bank: String,
    voices: Vec<u32>,
    /// The movie subtitle table (`menu.msgbnd` FMG 3), the bank's wave lengths (seconds, by
    /// name) and the subtitle lines to show (text, from, to in scene time).
    subs: Option<opends::fmg::Fmg>,
    lengths: HashMap<String, f32>,
    subtitles: Vec<(String, f32, f32)>,
}

impl Cutscene {
    /// Advances the scene by `dt`: plays the sounds it passes and shows the narration's
    /// subtitles (for as long as the line's voice, 5 s without sound).
    fn step(&mut self, dt: f32, audio: &mut opends::audio::Audio) {
        for cue in self.pb.advance(dt) {
            let Some(name) = cue.name() else { continue };
            if let Some((v, _)) = audio.play_event(&self.bank, &name, 0.9) {
                self.voices.push(v);
            }
            if let Some(text) = cue.subtitle(self.pb.scene.id).and_then(|i| self.subs.as_ref()?.get(i)) {
                let secs = self.lengths.get(&name).copied().unwrap_or(5.0);
                self.subtitles = opends::remo::subtitle_lines(text, cue.at, secs);
            }
        }
    }

    /// The subtitle line showing now.
    fn subtitle(&self) -> Option<&str> {
        self.subtitles.iter().find(|s| s.1 <= self.pb.t && self.pb.t < s.2).map(|s| s.0.as_str())
    }

    fn stop(&self, audio: &mut opends::audio::Audio) {
        for &v in &self.voices {
            audio.stop(v, 0.3);
        }
    }
}

/// A cutscene's overlay: the subtitle near the bottom, fading from and to black at its ends.
fn cutscene_rects(l: &mut Layers, cs: &Cutscene, w: u32, h: u32) {
    let ui = opends::ui::Layout::new(w, h);
    let (wf, hf, px, lh) = (ui.w, ui.h, ui.px, ui.lh);
    if let Some(s) = cs.subtitle() {
        let lines = wrap_w(Face::Menu, s, wf * 0.8, px);
        for (k, line) in lines.iter().enumerate() {
            let x = ((wf - tw(line, px)) / 2.0).round();
            let y = hf * 0.86 + (k as f32 - lines.len() as f32 + 1.0) * lh;
            l.text(line, x + 1.0, y + 1.0, px, [0.0, 0.0, 0.0, 0.8]);
            l.text(line, x, y, px, [0.92, 0.9, 0.85, 1.0]);
        }
    }
    let (t, end) = (cs.pb.t, cs.pb.scene.duration());
    let black = (1.0 - t / 0.5).max(1.0 - (end - t) / 0.5).clamp(0.0, 1.0);
    if black > 0.0 {
        l.above.push(([0.0, 0.0, wf, hf], [0.0, 0.0, 0.0, black]));
    }
}

/// Loads cutscene `id` in `map`: its origin from the map's MSB, its cast onto characters
/// (loading and uploading missing models). None when the scene can't be read.
#[allow(clippy::too_many_arguments)]
fn start_cutscene(id: i64, vfs: &Vfs, map: &str, world: &World, chars: &mut Vec<GpuChar>, args: &Args, white: u32, fallback: u32) -> Option<Cutscene> {
    let scene = match opends::remo::Scene::load(vfs, id) {
        Ok(s) => s,
        Err(e) => {
            logln!("cutscene {id}: {e}");
            return None;
        }
    };
    let parts: Vec<opends::remo::Placed> = vfs
        .read(&format!("/map/MapStudio/{map}.msb"))
        .ok()
        .and_then(|d| opends::msb::parse(&d).ok())
        .map(|m| m.parts.iter().map(|p| (p.name.clone(), p.pos, p.rot)).collect())
        .unwrap_or_default();
    let pb = opends::remo::Playback::new(scene, &parts);
    let mut names: Vec<String> = pb.scene.cuts.iter().flat_map(|c| c.cast()).filter(|n| n.starts_with('c')).collect();
    names.sort();
    names.dedup();
    let mut cast = Vec::new();
    let mut lib: Option<Library> = None;
    for n in names {
        let ci = if n == "c0000_0000" {
            world.hero.as_ref().map(|h| h.0)
        } else if let Some(npc) = world.npcs.iter().find(|x| x.name == n) {
            Some(npc.chr)
        } else if let Some(i) = chars.iter().position(|g| g.chr.name == n[..5]) {
            Some(i)
        } else {
            match Character::load_chr(vfs, &n[..5], lib.get_or_insert_with(|| Library::load(vfs)), args.chr_tex) {
                Ok(c) => {
                    chars.push(unsafe { upload_char(c, args.low, white, fallback) });
                    Some(chars.len() - 1)
                }
                Err(e) => {
                    logln!("cutscene {id}: cast {n}: {e}");
                    None
                }
            }
        };
        if let Some(ci) = ci {
            cast.push((n, ci));
        }
    }
    logln!("cutscene {id}: cast {:?}", cast.iter().map(|c| c.0.as_str()).collect::<Vec<_>>());
    let subs = opends::character::read_bnd(vfs, "/msg/ENGLISH/menu.msgbnd.dcx").ok().and_then(|fs| fs.into_iter().find(|f| f.id == 3)).and_then(|f| opends::fmg::parse(&f.data).ok());
    let bank = format!("frpg_p{id:06}");
    // Wave lengths from the bank's header, so subtitles keep time without sound too.
    let lengths = vfs
        .read(&format!("/sound/{bank}.fsb"))
        .ok()
        .and_then(|d| opends::fev::parse_fsb(&d).ok())
        .map(|f| f.samples.iter().map(|s| (s.name.trim_end_matches(".wav").to_string(), s.length_samples as f32 / s.freq.max(1) as f32)).collect())
        .unwrap_or_default();
    Some(Cutscene { pb, cast, bank, voices: Vec::new(), subs, lengths, subtitles: Vec::new() })
}

/// What to draw this frame of a cutscene: the cast in the current cut, posed by the scene, and
/// the map's other NPCs as they stand (cast members out of this cut are hidden).
fn cutscene_instances(cs: &Cutscene, world: &World, chars: &[GpuChar]) -> Vec<(usize, Vec<Affine>, [f32; 3], opends::actor::Look)> {
    let mut out = Vec::new();
    let Some((cut, t)) = cs.pb.cut() else { return out };
    let model = cs.pb.model();
    for (part, ci) in &cs.cast {
        let chr = &chars[*ci].chr;
        if let Some(pose) = cut.pose_for(t, part, &chr.skeleton) {
            let pos = opends::flver::affine_point(&model, pose.first().map_or([0.0; 3], |q| q.t));
            // The hero and NPCs keep their own display masks (a closed helm hides the face).
            let mask = if part == "c0000_0000" { world.hero_mask } else { world.npcs.iter().find(|n| n.name == *part).map_or(u64::MAX, |n| n.disp_mask) };
            out.push((*ci, opends::actor::world_skin(chr, &pose, &model), pos, opends::actor::Look { mask, ..Default::default() }));
        }
    }
    for (n, skin) in world.npcs.iter().zip(&world.npc_skins) {
        if n.visible() && !cs.cast.iter().any(|c| c.0 == n.name) {
            out.push((n.chr, skin.clone(), n.pos, n.look()));
        }
    }
    out
}

/// Perspective with X mirrored: FromSoftware data is left-handed (+X is to the right of +Z),
/// GL is right-handed. Without this the world renders mirrored (sword in the left hand,
/// strafing and mouse look reversed).
fn projection(fovy: f32, aspect: f32, near: f32, far: f32) -> opends::math::Mat4 {
    let mut m = perspective(fovy, aspect, near, far);
    m[0] = -m[0];
    m
}

/// The first session: the save to continue, or a new game (`--new-game` moves the save aside).
/// A testing start (`--at`): the named place or coordinates, a new character (or `--slot`'s,
/// read only); the session is never saved, so the player's progress is safe.
fn start_at(at: &str, args: &mut Args, vfs: &Vfs, saver: &mut Saver) -> Carry {
    let state = match saver.path.clone().filter(|p| args.slot_given && p.exists()).map(|p| Save::read(&p)) {
        Some(Ok(s)) => {
            eprintln!("--at: slot {}'s character ({} level {})", args.slot + 1, s.class, s.progress.level);
            args.class = s.class;
            resume(s).state
        }
        Some(Err(e)) => {
            eprintln!("--at: cannot read slot {}: {e}; a new character instead", args.slot + 1);
            None
        }
        None => None,
    };
    saver.slots.clear();
    saver.path = None;
    saver.start_clock(0.0);
    eprintln!("--at {at}: a testing session, nothing is saved");
    let (map, arrive) = match opends::places::find(at) {
        Some(p) => {
            let msb = vfs.read(&format!("/map/MapStudio/{}.msb", p.map)).ok().and_then(|d| opends::msb::parse(&d).ok());
            let spot = msb.as_ref().and_then(|m| opends::places::spot(m, p));
            if spot.is_none() {
                eprintln!("--at {at}: gate {} not found in {}; starting at the map's start", p.gate, p.map);
            }
            (p.map.to_string(), spot)
        }
        None => {
            let (map, pos, yaw) = opends::places::parse_coords(at).expect("checked when parsing");
            (map, Some((pos, yaw)))
        }
    };
    args.map = map.clone();
    // Harness `respawned`: arrive as a respawn in another map does.
    let respawned = args.shot_input.split(',').any(|w| w.trim() == "respawned");
    Carry { map, arrive, state, placed: true, respawned, ..Default::default() }
}

fn start(args: &mut Args, vfs: &Vfs, saver: &mut Saver) -> Carry {
    if let Some(at) = args.at.clone() {
        return start_at(&at, args, vfs, saver);
    }
    let mut carry = Carry { map: args.map.clone(), ..Default::default() };
    saver.start_clock(0.0);
    if let Some(p) = saver.path.clone().filter(|p| p.exists()) {
        if args.new_game {
            let bak = p.with_extension("bak");
            match std::fs::rename(&p, &bak) {
                Ok(()) => eprintln!("New game: the old save is kept as {}", bak.display()),
                Err(e) => eprintln!("New game: could not move the old save aside ({e}); it will be overwritten"),
            }
        } else {
            match Save::read(&p) {
                Ok(s) => {
                    eprintln!("Continuing from {} ({} at {:?}); --new-game starts over", p.display(), s.map, s.pos);
                    args.class = s.class;
                    saver.start_clock(s.playtime);
                    carry = resume(s);
                }
                Err(e) => {
                    eprintln!("Cannot read the save {}: {e}\nFix or move it, or start over with --new-game (it is kept as .bak).", p.display());
                    std::process::exit(1);
                }
            }
        }
    }
    carry
}

fn main() {
    let mut args = parse_args();
    GOD.store(args.god, std::sync::atomic::Ordering::Relaxed);
    TONE.store(std::env::var_os("OPENDS_TONE").is_some(), std::sync::atomic::Ordering::Relaxed);
    NO_ENVDIF.store(std::env::var_os("OPENDS_NO_ENVDIF").is_some(), std::sync::atomic::Ordering::Relaxed);
    DIR3.store(std::env::var_os("OPENDS_DIR3").is_some(), std::sync::atomic::Ordering::Relaxed);
    let mut saver = Saver::new(&args);
    let vfs = Arc::new(Vfs::open(&args.game).unwrap_or_else(|e| {
        eprintln!("Cannot open Dark Souls data in '{}': {e}\nPass the game folder as the first argument.", args.game);
        std::process::exit(1);
    }));
    let sdl = sdl2::init().expect("sdl init");
    let video = sdl.video().expect("video");
    {
        let a = video.gl_attr();
        // GLES 2 on Linux (R36S / ArkOS); Windows and macOS use a legacy desktop GL 2.1
        // context, which compiles the same version-less GLSL shaders.
        if cfg!(target_os = "linux") {
            a.set_context_profile(GLProfile::GLES);
            a.set_context_version(2, 0);
        } else if cfg!(target_os = "macos") {
            a.set_context_profile(GLProfile::Compatibility);
            a.set_context_version(2, 1);
        }
        a.set_depth_size(24);
    }
    let mut wb = video.window("openDS", args.size.0, args.size.1);
    wb.opengl();
    if args.screenshot.is_some() {
        wb.hidden();
    } else {
        // Any size: every frame draws at the window's drawable size.
        wb.resizable().position_centered();
        if args.fullscreen || cfg!(target_os = "linux") {
            wb.fullscreen_desktop();
        }
    }
    let window = wb.build().expect("window");
    let _ctx = window.gl_create_context().expect("gl context");
    gl::load_with(|s| video.gl_get_proc_address(s) as *const _);
    // `OPENDS_NO_VSYNC=1`: uncapped, for `--bench` (the frame rate otherwise stops at the display's).
    let vsync = if std::env::var_os("OPENDS_NO_VSYNC").is_some() {
        let _ = video.gl_set_swap_interval(SwapInterval::Immediate);
        false
    } else {
        video.gl_set_swap_interval(SwapInterval::VSync).is_ok()
    };
    unsafe {
        let v = std::ffi::CStr::from_ptr(gl::GetString(gl::VERSION) as *const _);
        logln!("GL version: {} (vsync {vsync})", v.to_string_lossy());
    }


    let prog = unsafe { Prog::new(!args.low) };
    let sprog = unsafe { Prog::skinned() };
    // DS1's shadows: normal mode only (`--low` skips them, as on the R36S); `OPENDS_NO_SHADOWS=1`
    // to compare. [?] Off by default on Linux (GLES 2): its fragment shaders run at mediump,
    // too coarse for the packed depth, and untested; `OPENDS_SHADOWS=1` turns them on there.
    let gles = cfg!(target_os = "linux");
    let want = !args.low && std::env::var_os("OPENDS_NO_SHADOWS").is_none() && (!gles || std::env::var_os("OPENDS_SHADOWS").is_some());
    let shadows = if want { unsafe { shadow_map() } } else { None };
    unsafe {
        let mut n = 0;
        gl::GetIntegerv(gl::MAX_VERTEX_UNIFORM_VECTORS, &mut n);
        logln!("GL_MAX_VERTEX_UNIFORM_VECTORS = {n} (skinned shader needs ~130)");
    }
    let hud = unsafe { Hud::new() };
    let hud_icons = std::cell::RefCell::new(HudIcons::new(&vfs, !args.bitmap_font));
    let controllers = sdl.game_controller().ok();
    let mut pads = Vec::new();
    if let Some(gc) = &controllers {
        for i in 0..gc.num_joysticks().unwrap_or(0) {
            if gc.is_game_controller(i) {
                match gc.open(i) {
                    Ok(c) => {
                        logln!("controller {}: {}", i, c.name());
                        pads.push(c);
                    }
                    Err(e) => logln!("controller {i} open failed: {e}"),
                }
            } else {
                logln!("joystick {i} has no controller mapping");
            }
        }
    }
    let mut events = sdl.event_pump().expect("events");
    sdl.mouse().set_relative_mouse_mode(args.screenshot.is_none());
    // Sound: the mixer runs on SDL's audio thread; without a device the game stays silent.
    let (audio_tx, _audio_device) = open_audio(&sdl, &args);
    let audio = std::cell::RefCell::new(opends::audio::Audio::new(audio_tx));
    audio.borrow_mut().load_bank(&vfs, opends::audio::MAIN_BANK);
    let gpu = Gpu { window: &window, prog: &prog, sprog: &sprog, hud: &hud, hud_icons: &hud_icons, pads: &pads, audio: &audio, shadows: shadows.as_ref() };
    if let Some((name, from)) = args.movie.clone() {
        play_movie(&name, from, &args, &vfs, &gpu, &mut events);
        return;
    }
    // DS1's logo forms (frpg_title) before the title page, once a launch.
    if args.title && args.movies && play_movie(opends::movie::TITLE, 0.0, &args, &vfs, &gpu, &mut events) == MovieEnd::Quit {
        return;
    }
    // Each map runs as a session; travelling (map border or event warp) starts the next one.
    // Quit Game (Start menu) saves and goes back to the title screen.
    loop {
        if args.title {
            // An unreadable save shows as an empty slot; a new game there keeps it as .bak.
            let slots: Vec<Option<Save>> = saver.slots.iter().map(|p| p.exists().then(|| Save::read(p).ok()).flatten()).collect();
            let (outcome, name) = title_screen(&args, &vfs, &gpu, &mut events, &slots);
            match outcome {
                opends::title::Outcome::Quit => return,
                opends::title::Outcome::LoadGame(slot) => {
                    saver.choose(slot);
                    args.new_game = false;
                }
                opends::title::Outcome::NewGame(class, gift, slot) => {
                    eprintln!("New game: {name:?}, class {class}, gift {gift} in {}, slot {}", opends::title::NEW_GAME_MAP, slot + 1);
                    saver.choose(slot);
                    args.new_game = true;
                    args.class = class;
                    args.gift = gift;
                    args.name = name;
                    args.map = opends::title::NEW_GAME_MAP.into();
                    // The Age of Fire, between making the character and the Asylum's cell.
                    if args.movies && play_movie(opends::movie::OPENING, 0.0, &args, &vfs, &gpu, &mut events) == MovieEnd::Quit {
                        return;
                    }
                }
            }
        }
        let mut carry = start(&mut args, &vfs, &mut saver);
        let mut to_title = false;
        while let Some(next) = run_map(&args, &vfs, &gpu, &mut events, &mut saver, carry, &mut to_title) {
            carry = next;
        }
        if !(to_title && args.title) {
            return;
        }
    }
}

/// `OPENDS_BENCH_MOVE=x,y` (dev): a bench holds the move stick there (forward is `0,1`), to
/// hear a walk without a hand on the keys (with `SDL_AUDIODRIVER=disk` its sound goes to a file).
fn bench_move() -> Option<[f32; 2]> {
    static MOVE: std::sync::OnceLock<Option<[f32; 2]>> = std::sync::OnceLock::new();
    *MOVE.get_or_init(|| {
        let s = std::env::var("OPENDS_BENCH_MOVE").ok()?;
        let (x, y) = s.split_once(',')?;
        Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
    })
}

/// `OPENDS_BENCH_DIE=3`: a `--bench` run kills the hero at that second.
fn bench_die() -> Option<f32> {
    static DIE: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *DIE.get_or_init(|| std::env::var("OPENDS_BENCH_DIE").ok()?.trim().parse().ok())
}

/// `OPENDS_BENCH_PRESS=2.0,5.5`: a `--bench` run presses interact (talk, open) at those seconds.
fn bench_press() -> &'static [f32] {
    static PRESS: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    PRESS.get_or_init(|| std::env::var("OPENDS_BENCH_PRESS").map(|s| s.split(',').filter_map(|t| t.trim().parse().ok()).collect()).unwrap_or_default())
}

/// SDL's audio callback around the library's mixer.
struct AudioOut(opends::audio::Mixer);

impl sdl2::audio::AudioCallback for AudioOut {
    type Channel = i16;

    fn callback(&mut self, out: &mut [i16]) {
        self.0.mix(out);
    }
}

/// Opens stereo 16-bit output; `None` (silence) without a device or with `--no-audio`.
fn open_audio(sdl: &sdl2::Sdl, args: &Args) -> (Option<std::sync::mpsc::Sender<opends::audio::Cmd>>, Option<sdl2::audio::AudioDevice<AudioOut>>) {
    if !args.audio {
        return (None, None);
    }
    let sub = match sdl.audio() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("No sound: {e}");
            return (None, None);
        }
    };
    let (mixer, tx) = opends::audio::Mixer::new(opends::audio::RATE);
    let want = sdl2::audio::AudioSpecDesired { freq: Some(opends::audio::RATE as i32), channels: Some(2), samples: Some(1024) };
    match sub.open_playback(None, &want, |spec| {
        let mut m = mixer;
        m.set_rate(spec.freq.max(1) as u32);
        logln!("audio: {} Hz, {} channels, {} samples", spec.freq, spec.channels, spec.samples);
        AudioOut(m)
    }) {
        Ok(dev) => {
            dev.resume();
            (Some(tx), Some(dev))
        }
        Err(e) => {
            eprintln!("No sound device: {e}");
            (None, None)
        }
    }
}

/// The log-mean luminance of the frame just drawn (before the HUD), from 24 rows, every 4th
/// pixel: what DS1's eye adaptation measures (its scene, downscaled to 16 samples).
fn frame_luminance(w: u32, h: u32) -> f32 {
    const ROWS: u32 = 24;
    let mut row = vec![0u8; (w * 4) as usize];
    let mut px = Vec::with_capacity(row.len() * ROWS as usize / 4);
    for i in 0..ROWS {
        let y = h * (2 * i + 1) / (2 * ROWS);
        unsafe { gl::ReadPixels(0, y as i32, w as i32, 1, gl::RGBA, gl::UNSIGNED_BYTE, row.as_mut_ptr() as *mut _) };
        for p in row.chunks_exact(16) {
            px.extend_from_slice(&p[..4]);
        }
    }
    opends::drawparam::log_mean_luminance(&px)
}

/// Seconds between the eye adaptation's measurements: each read waits for the GPU (about 2 ms
/// at 1280x720 on an M1), and DS1's quickest rows (speed 5) take 0.3 s to move it halfway.
const EXPOSURE_PERIOD: f32 = 0.1;

/// The ToneMapBank row DS1 adapts by: the collision underfoot's, else the map's first light's.
fn tone_map_at(envs: &[opends::drawparam::Env], hero_env: Option<usize>, spawn_env: usize) -> opends::drawparam::ToneMap {
    hero_env.or(Some(spawn_env)).and_then(|k| envs.get(k)).map(|e| e.tone_map).unwrap_or_default()
}

/// Writes the frame just drawn (before the swap) to `path` as a PNG.
fn write_screenshot(path: &str, w: u32, h: u32) {
    let mut px = vec![0u8; (w * h * 4) as usize];
    unsafe {
        gl::ReadPixels(0, 0, w as i32, h as i32, gl::RGBA, gl::UNSIGNED_BYTE, px.as_mut_ptr() as *mut _);
    }
    let row = (w * 4) as usize;
    let mut flipped = Vec::with_capacity(px.len());
    for y in (0..h as usize).rev() {
        flipped.extend_from_slice(&px[y * row..(y + 1) * row]);
    }
    let f = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut wr| wr.write_image_data(&flipped)).expect("png write");
}

/// HudIcons keys of the title's logo and subtitle pictures.
const LOGO_KEY: i64 = -1;
const SUBTITLE_KEY: i64 = -2;

/// What the title screen shows besides its state: the game's words, the classes and the
/// save's summary.
struct TitleData {
    words: opends::title::Words,
    classes: Vec<opends::title::ClassInfo>,
    gifts: Vec<opends::title::GiftInfo>,
    /// Each save slot: ("Pyromancer", "Lv 7  3h 24m", detail lines), or `None` when empty.
    slots: Vec<Option<(String, String, Vec<String>)>>,
    /// Logo and subtitle sizes in texels.
    logo: Option<((f32, f32), (f32, f32))>,
    /// Each class's starting gear as the Create page's grid shows it ([`opends::equip::GRID`]:
    /// weapons and quick items, shields and ammunition, armour and rings): icon ids.
    kits: Vec<[[Option<i64>; 7]; 3]>,
    /// Each gift's ring icon (it goes in a ring slot), if it is one.
    gift_rings: Vec<Option<i64>>,
}

/// The title screen until the player picks LOAD GAME, a class for NEW GAME, or quits.
/// `--title-keys up,down,ok,back` (with `--screenshot`) plays keys, captures and quits.
const MOVIE_VS: &str = "attribute vec2 a_pos; attribute vec2 a_uv; varying vec2 v_uv;
void main(){ v_uv = a_uv; gl_Position = vec4(a_pos, 0.0, 1.0); }";
/// JFIF's full-range YCbCr to RGB; sampling the half-size chroma planes linearly upsamples them.
const MOVIE_FS: &str = "#ifdef GL_ES
precision mediump float;
#endif
uniform sampler2D u_y; uniform sampler2D u_cb; uniform sampler2D u_cr; varying vec2 v_uv;
void main(){ float y = texture2D(u_y, v_uv).r; float cb = texture2D(u_cb, v_uv).r - 0.50196; float cr = texture2D(u_cr, v_uv).r - 0.50196;
gl_FragColor = vec4(y + 1.402 * cr, y - 0.344136 * cb - 0.714136 * cr, y + 1.772 * cb, 1.0); }";
const MOVIE_UNIFORMS: [&str; 3] = ["u_y", "u_cb", "u_cr"];
/// GL_LUMINANCE: one channel read as .r, in GLES 2 and desktop GL 2.1 (the `gl` crate's core
/// bindings leave it out).
const GL_LUMINANCE: u32 = 0x1909;

/// How a movie ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MovieEnd {
    /// Played to its end, skipped, or not converted (nothing shown).
    Done,
    /// The window was closed (or a `--movie` screenshot was taken).
    Quit,
}

/// A movie frame on the GPU: the Y, Cb and Cr planes as three luminance textures (GLES 2 and
/// desktop GL 2.1 alike), turned to RGB in [`MOVIE_FS`].
struct MovieGl {
    prog: Prog,
    tex: [u32; 3],
    vbo: u32,
    sizes: [(usize, usize); 3],
}

impl MovieGl {
    unsafe fn new() -> MovieGl {
        unsafe {
            let prog = Prog::build(MOVIE_VS, MOVIE_FS, &["a_pos", "a_uv"], &MOVIE_UNIFORMS);
            let mut tex = [0u32; 3];
            gl::GenTextures(3, tex.as_mut_ptr());
            for &t in &tex {
                gl::BindTexture(gl::TEXTURE_2D, t);
                gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as i32);
                gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR as i32);
                gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE as i32);
                gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE as i32);
            }
            let mut vbo = 0;
            gl::GenBuffers(1, &mut vbo);
            MovieGl { prog, tex, vbo, sizes: [(0, 0); 3] }
        }
    }

    unsafe fn upload(&mut self, p: &opends::jpeg::Planes) {
        unsafe {
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            for (i, (data, w, h)) in [(&p.y, p.w, p.h), (&p.cb, p.cw, p.ch), (&p.cr, p.cw, p.ch)].into_iter().enumerate() {
                gl::BindTexture(gl::TEXTURE_2D, self.tex[i]);
                if self.sizes[i] == (w, h) {
                    gl::TexSubImage2D(gl::TEXTURE_2D, 0, 0, 0, w as i32, h as i32, GL_LUMINANCE, gl::UNSIGNED_BYTE, data.as_ptr() as *const _);
                } else {
                    gl::TexImage2D(gl::TEXTURE_2D, 0, GL_LUMINANCE as i32, w as i32, h as i32, 0, GL_LUMINANCE, gl::UNSIGNED_BYTE, data.as_ptr() as *const _);
                    self.sizes[i] = (w, h);
                }
            }
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 4);
        }
    }

    /// The picture's rectangle in a `w` x `h` window: as large as fits, its shape kept (black
    /// bars on a 4:3 screen such as the R36S's).
    fn rect(&self, w: u32, h: u32) -> [f32; 4] {
        let (vw, vh) = (self.sizes[0].0.max(1) as f32, self.sizes[0].1.max(1) as f32);
        let s = (w as f32 / vw).min(h as f32 / vh);
        let (pw, ph) = (vw * s, vh * s);
        let (x0, y0) = (((w as f32 - pw) / 2.0).round(), ((h as f32 - ph) / 2.0).round());
        [x0, y0, x0 + pw, y0 + ph]
    }

    unsafe fn draw(&self, w: u32, h: u32) {
        let r = self.rect(w, h);
        let (wf, hf) = (w as f32, h as f32);
        let (x0, x1, y0, y1) = (r[0] / wf * 2.0 - 1.0, r[2] / wf * 2.0 - 1.0, 1.0 - r[1] / hf * 2.0, 1.0 - r[3] / hf * 2.0);
        let v: [f32; 24] = [x0, y0, 0.0, 0.0, x1, y0, 1.0, 0.0, x1, y1, 1.0, 1.0, x0, y0, 0.0, 0.0, x1, y1, 1.0, 1.0, x0, y1, 0.0, 1.0];
        unsafe {
            gl::UseProgram(self.prog.id);
            gl::Disable(gl::DEPTH_TEST);
            gl::Disable(gl::CULL_FACE);
            gl::Disable(gl::BLEND);
            for i in 2..8 {
                gl::DisableVertexAttribArray(i);
            }
            gl::BindBuffer(gl::ARRAY_BUFFER, self.vbo);
            gl::BufferData(gl::ARRAY_BUFFER, (v.len() * 4) as isize, v.as_ptr() as *const _, gl::STREAM_DRAW);
            for (i, off) in [0usize, 2].into_iter().enumerate() {
                gl::EnableVertexAttribArray(i as u32);
                gl::VertexAttribPointer(i as u32, 2, gl::FLOAT, gl::FALSE, 16, (off * 4) as *const _);
            }
            for (i, n) in MOVIE_UNIFORMS.iter().enumerate() {
                gl::ActiveTexture(gl::TEXTURE0 + i as u32);
                gl::BindTexture(gl::TEXTURE_2D, self.tex[i]);
                gl::Uniform1i(self.prog.u(n), i as i32);
            }
            gl::DrawArrays(gl::TRIANGLES, 0, 6);
            gl::ActiveTexture(gl::TEXTURE0);
            // Leave only attribute 0 enabled, as the other renderers expect.
            gl::DisableVertexAttribArray(1);
            gl::Enable(gl::DEPTH_TEST);
        }
    }
}

impl Drop for MovieGl {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteTextures(3, self.tex.as_ptr());
            gl::DeleteBuffers(1, &self.vbo);
            gl::DeleteProgram(self.prog.id);
        }
    }
}

/// A movie's subtitle in the talk font, centred on DS1's line within the picture `r`: in part
/// 1 its middle sits at 0.895 of the picture's height and the longest line ("And amongst the
/// living...") spans 0.647 of its width.
fn movie_subtitle(l: &mut Layers, s: &str, r: [f32; 4]) {
    const LONGEST: &str = "And amongst the living are seen, carriers of the accursed Darksign.";
    let (pw, ph) = (r[2] - r[0], r[3] - r[1]);
    let px = 0.647 * pw / tw_in(Face::Talk, LONGEST, 1.0).max(1.0);
    let x = (r[0] + (pw - tw_in(Face::Talk, s, px)) / 2.0).round();
    let mid = r[1] + 0.895 * ph;
    l.text_in(Face::Talk, s, x, (mid - opends::font::HEIGHT * px / 2.0).round(), px, [1.0; 4]);
}

/// Plays movie `name` from `from` seconds ([`opends::movie`]): its frames, its sound on the
/// music bus and the opening's subtitles. A key or pad A / B / Start skips it (DS1's Start).
/// A movie not converted yet plays as nothing (`tools/convert_movies.sh`, logged). With
/// `--screenshot` it draws the frame at `from` and returns [`MovieEnd::Quit`].
fn play_movie(name: &str, from: f32, args: &Args, vfs: &Vfs, gpu: &Gpu, events: &mut sdl2::EventPump) -> MovieEnd {
    use sdl2::controller::Button;
    let Some(files) = opends::movie::files(std::path::Path::new(&args.game), name, args.low) else {
        logln!("movie {name}: not converted (run tools/convert_movies.sh \"<game folder>\")");
        return MovieEnd::Done;
    };
    let mut movie = match opends::movie::Movie::open(&files.video) {
        Ok(m) => m,
        Err(e) => {
            logln!("movie {name}: {e}");
            return MovieEnd::Done;
        }
    };
    let subs = (!opends::movie::subtitles(name).is_empty())
        .then(|| opends::character::read_bnd(vfs, "/msg/ENGLISH/menu.msgbnd.dcx").ok())
        .flatten()
        .and_then(|fs| fs.into_iter().find(|f| f.id == 3))
        .and_then(|f| opends::fmg::parse(&f.data).ok());
    let shot = args.screenshot.clone();
    // The sound starts from the beginning only (a `--movie` start past 0 plays silent).
    let voice = if shot.is_none() && from <= 0.0 {
        files.audio.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|d| gpu.audio.borrow_mut().play_mp3(Arc::new(d), 1.0))
    } else {
        None
    };
    logln!("movie {name}: {}{}", files.video.display(), if voice.is_some() { " with sound" } else { "" });
    let mut gl = unsafe { MovieGl::new() };
    let t0 = Instant::now();
    // Pad buttons held as the movie starts (the press that started it) don't skip it.
    let mut held = true;
    let mut shown = 0usize;
    let mut how = String::from("ended");
    let end = 'movie: loop {
        for e in events.poll_iter() {
            match e {
                Event::Quit { .. } => {
                    how = "window closed".into();
                    break 'movie MovieEnd::Quit;
                }
                Event::KeyDown { keycode: Some(k), keymod, repeat: false, .. } if fullscreen_key(k, keymod) => toggle_fullscreen(gpu.window),
                Event::KeyDown { keycode, repeat: false, .. } => {
                    how = format!("skipped ({keycode:?})");
                    break 'movie MovieEnd::Done;
                }
                _ => {}
            }
        }
        let pressed = gpu.pads.iter().any(|p| [Button::A, Button::B, Button::Start].into_iter().any(|b| p.button(b)));
        if pressed && !held {
            how = "skipped (pad)".into();
            break 'movie MovieEnd::Done;
        }
        held = pressed;
        let t = from as f64 + if shot.is_some() { 0.0 } else { t0.elapsed().as_secs_f64() };
        if movie.seek(t) {
            if let Some(p) = &movie.frame {
                unsafe { gl.upload(p) };
                shown += 1;
            }
        }
        if movie.done && shot.is_none() {
            break 'movie MovieEnd::Done;
        }
        let (w, h) = gpu.window.drawable_size();
        unsafe {
            gl::Viewport(0, 0, w as i32, h as i32);
            gl::ClearColor(0.0, 0.0, 0.0, 1.0);
            gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
            if movie.frame.is_some() {
                gl.draw(w, h);
            }
        }
        let line = opends::movie::subtitle_at(name, t as f32).and_then(|i| subs.as_ref()?.get(i));
        if let Some(s) = line {
            let mut l = Layers::default();
            movie_subtitle(&mut l, s, gl.rect(w, h));
            unsafe { gpu.hud.draw_layers(&mut gpu.hud_icons.borrow_mut(), &l, w, h) };
        }
        if let Some(path) = &shot {
            write_screenshot(path, w, h);
            eprintln!("screenshot {path}: movie {name} at {t:.2}s, frame {:?}, subtitle {line:?}", movie.shown);
            break 'movie MovieEnd::Quit;
        }
        gpu.window.gl_swap_window();
        std::thread::sleep(Duration::from_millis(4));
    };
    if let Some(v) = voice {
        gpu.audio.borrow_mut().stop(v, 0.3);
    }
    // Frames drawn against frames passed: fewer means the machine dropped some to keep time.
    let secs = t0.elapsed().as_secs_f64();
    logln!("movie {name}: {how} after {secs:.1}s, {shown} frames drawn of {}", movie.shown.map_or(0, |s| s + 1).saturating_sub(opends::movie::Movie::index_at(from as f64)));
    end
}

/// The title's outcome, with the name given on the Create page.
fn title_screen(args: &Args, vfs: &Vfs, gpu: &Gpu, events: &mut sdl2::EventPump, saves: &[Option<Save>]) -> (opends::title::Outcome, String) {
    use opends::title::{Key, Outcome, Title};
    use sdl2::controller::Button;
    let gp = GameParams::load(vfs).unwrap_or_else(|e| {
        eprintln!("Cannot read the game params: {e}");
        std::process::exit(1);
    });
    let text = opends::title::MenuText::load(vfs);
    let names = opends::inventory::ItemNames::load(vfs);
    let classes = opends::title::classes(&gp, &text, &names);
    let gifts = opends::title::gifts(&gp, &text, &names);
    let slot_lines = saves
        .iter()
        .map(|s| {
            s.as_ref().map(|s| {
                let class = classes.iter().find(|c| c.id == s.class).map_or("Undead", |c| c.name.as_str());
                let class = if s.progress.name.is_empty() { class } else { s.progress.name.as_str() };
                let played = opends::save::format_playtime(s.playtime);
                let p = &s.progress;
                let detail = vec![format!("Level {}", p.level), format!("Souls {}", p.souls), format!("Humanity {}", p.humanity), format!("Deaths {}", s.deaths), String::new(), format!("Played {played}")];
                (class.to_string(), format!("Lv {}  {played}", p.level), detail)
            })
        })
        .collect();
    let logo = opends::title::logo(vfs).map(|(logo, sub)| {
        let mut icons = gpu.hud_icons.borrow_mut();
        unsafe {
            icons.insert_image(LOGO_KEY, &logo);
            icons.insert_image(SUBTITLE_KEY, &sub);
        }
        ((logo.w as f32, logo.h as f32), (sub.w as f32, sub.h as f32))
    });
    let kits = classes.iter().map(|c| create_kit(&gp, c.id as i64)).collect();
    let gift_rings = gifts.iter().map(|g| {
        let ring = opends::equip::init_ids(&gp, g.id as i64)[6];
        (ring > 0).then(|| opends::icons::icon_id(&gp, opends::inventory::ItemKind::Accessory, ring, false)).flatten()
    }).collect();
    let data = TitleData { words: opends::title::Words::new(&text), classes, gifts, slots: slot_lines, logo, kits, gift_rings };
    {
        let mut a = gpu.audio.borrow_mut();
        if a.load_bank(vfs, opends::audio::TITLE_BANK) {
            a.music(opends::audio::TITLE_BANK, opends::audio::TITLE_MUSIC, 0.9, 2.0);
        }
    }
    let click = |name: &str| {
        gpu.audio.borrow_mut().play(opends::audio::MAIN_BANK, name, 0.6, 0.0);
    };
    let mut t = Title::new(saves.iter().map(Option::is_some).collect(), data.classes.len());
    let t0 = Instant::now();
    let mut held = [false; 6];
    // A frame's input: a menu key, or, entering the name, typed text, Backspace (a pad's
    // left) and a pad's right (a new letter).
    enum Act {
        Key(Key),
        Type(String),
        Erase,
        Add,
    }
    // Text input only while the name is entered: the key that opened it isn't typed, and no
    // IME pops up elsewhere.
    let text_input = gpu.window.subsystem().text_input();
    text_input.stop();
    let outcome = 'title: loop {
        let mut acts = Vec::new();
        if let Some(script) = &args.title_keys {
            for k in script.split(',').filter(|k| !k.trim().is_empty()) {
                let k = k.trim();
                acts.push(match k {
                    "up" => Act::Key(Key::Up),
                    "down" => Act::Key(Key::Down),
                    "back" => Act::Key(Key::Back),
                    "erase" => Act::Erase,
                    _ => k.strip_prefix("type:").map_or(Act::Key(Key::Ok), |s| Act::Type(s.to_string())),
                });
            }
        }
        let naming = t.screen == opends::title::Screen::Name;
        for e in events.poll_iter() {
            match e {
                Event::Quit { .. } => break 'title (Outcome::Quit, String::new()),
                Event::KeyDown { keycode: Some(k), keymod, repeat: false, .. } if fullscreen_key(k, keymod) => toggle_fullscreen(gpu.window),
                // Entering the name: letters come as text (W, S, E and Space included); Enter
                // keeps it, Esc goes back, Backspace (held too) erases.
                Event::TextInput { text, .. } if naming => acts.push(Act::Type(text)),
                Event::KeyDown { keycode: Some(k), repeat, .. } if naming => acts.extend(match k {
                    Keycode::Backspace => Some(Act::Erase),
                    Keycode::Return | Keycode::KpEnter if !repeat => Some(Act::Key(Key::Ok)),
                    Keycode::Escape if !repeat => Some(Act::Key(Key::Back)),
                    Keycode::Up if !repeat => Some(Act::Key(Key::Up)),
                    Keycode::Down if !repeat => Some(Act::Key(Key::Down)),
                    _ => None,
                }),
                Event::KeyDown { keycode: Some(k), repeat: false, .. } => acts.extend(match k {
                    Keycode::Up | Keycode::W => Some(Key::Up),
                    Keycode::Down | Keycode::S => Some(Key::Down),
                    Keycode::Return | Keycode::KpEnter | Keycode::Space | Keycode::Q | Keycode::E => Some(Key::Ok),
                    Keycode::Escape | Keycode::Backspace => Some(Key::Back),
                    _ => None,
                }.map(Act::Key)),
                _ => {}
            }
        }
        // Pad buttons and the left stick, on press (right and left only edit the name).
        let mut now = [false; 6];
        for p in gpu.pads {
            let (x, y) = (p.axis(sdl2::controller::Axis::LeftX), p.axis(sdl2::controller::Axis::LeftY));
            now[0] |= p.button(Button::DPadUp) || y < -20000;
            now[1] |= p.button(Button::DPadDown) || y > 20000;
            now[2] |= p.button(Button::A) || p.button(Button::Start);
            now[3] |= p.button(Button::B);
            now[4] |= p.button(Button::DPadRight) || x > 20000;
            now[5] |= p.button(Button::DPadLeft) || x < -20000;
        }
        for (i, k) in [Key::Up, Key::Down, Key::Ok, Key::Back].into_iter().enumerate() {
            if now[i] && !held[i] {
                acts.push(Act::Key(k));
            }
        }
        if now[4] && !held[4] {
            acts.push(Act::Add);
        }
        if now[5] && !held[5] {
            acts.push(Act::Erase);
        }
        held = now;
        for a in acts {
            let k = match a {
                Act::Key(k) => k,
                Act::Type(s) => {
                    t.type_text(&s);
                    continue;
                }
                Act::Erase => {
                    t.erase();
                    continue;
                }
                Act::Add => {
                    t.add_letter();
                    continue;
                }
            };
            // Back on PRESS START leaves the game (Esc on a keyboard).
            if k == Key::Back && t.screen == opends::title::Screen::PressStart {
                break 'title (Outcome::Quit, String::new());
            }
            click(match k {
                Key::Up | Key::Down => "CURSOL_MOVE",
                Key::Ok => "CURSOL_OK",
                Key::Back => "CURSOL_CANCEL",
            });
            if let Some(o) = t.key(k) {
                break 'title (o, t.name.clone());
            }
        }
        match (t.screen == opends::title::Screen::Name, text_input.is_active()) {
            (true, false) => text_input.start(),
            (false, true) => text_input.stop(),
            _ => {}
        }
        let (w, h) = gpu.window.drawable_size();
        let layers = title_rects(&t, &data, t0.elapsed().as_secs_f32(), w, h);
        unsafe {
            gl::Viewport(0, 0, w as i32, h as i32);
            gl::ClearColor(0.0, 0.0, 0.0, 1.0);
            gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
            for l in &layers {
                gpu.hud.draw_layers(&mut gpu.hud_icons.borrow_mut(), l, w, h);
            }
        }
        if let (Some(path), Some(_)) = (&args.screenshot, &args.title_keys) {
            write_screenshot(path, w, h);
            eprintln!("screenshot {path}: title {:?} name {:?}", t.screen, t.name);
            break 'title (Outcome::Quit, String::new());
        }
        gpu.window.gl_swap_window();
        std::thread::sleep(Duration::from_millis(15));
    };
    let mut icons = gpu.hud_icons.borrow_mut();
    unsafe {
        icons.remove(LOGO_KEY);
        icons.remove(SUBTITLE_KEY);
    }
    let mut a = gpu.audio.borrow_mut();
    if outcome.0 != Outcome::Quit {
        a.play(opends::audio::MAIN_BANK, "GAMESTART", 0.8, 0.0);
    }
    // The music fades while the map loads; its stream keeps the bank's data until then.
    a.stop_music(2.0);
    a.drop_bank(opends::audio::TITLE_BANK);
    outcome
}

/// The class page: the classes and the selected one's description, level, attributes, gear.
fn class_page(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, t: &opends::title::Title, d: &TitleData) {
    let (px, lh) = (ui.px, ui.lh);
    let rows: Vec<MenuRow> = d
        .classes
        .iter()
        .map(|c| MenuRow { icon: None, label: c.name.clone(), right: format!("Lv {}", c.progress.level), col: MENU_TEXT })
        .collect();
    menu_frame(l, ui, f, &d.words.select_class, "A/E choose   B back", rows.len(), t.class);
    menu_list(l, ui, f, &rows, Some(t.class));
    if let Some(c) = d.classes.get(t.class) {
        let width = inner_w(f, f.detail);
        let mut lines: Vec<(String, [f32; 4])> = vec![(c.name.clone(), MENU_TITLE)];
        lines.extend(c.text.iter().map(|s| (s.clone(), MENU_TEXT)));
        lines.push((String::new(), MENU_TEXT));
        lines.push((format!("Level {}", c.progress.level), MENU_TITLE));
        for (n, v) in opends::progress::ATTR_NAMES.iter().zip(c.progress.attrs) {
            lines.push((format!("{n}\t{v}"), MENU_TEXT));
        }
        lines.push((String::new(), MENU_TEXT));
        lines.extend(c.gear.iter().map(|g| (g.clone(), MENU_DIM)));
        let inset = f.border + f.pad;
        let fit = ((f.detail[3] - f.detail[1] - 2.0 * inset) / lh).floor().max(1.0) as usize;
        for (n, (s, col)) in lines.iter().take(fit).enumerate() {
            l.line(s, f.detail[0] + inset, f.detail[1] + inset + n as f32 * lh, width, px, *col);
        }
    }
}

/// LOAD GAME's slot list, or the slot a new game goes in: class, level and play time per slot.
fn slot_page(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, t: &opends::title::Title, d: &TitleData) {
    use opends::title::Screen;
    let rows: Vec<MenuRow> = d
        .slots
        .iter()
        .enumerate()
        .map(|(n, s)| match s {
            Some((class, info, _)) => MenuRow { icon: None, label: format!("{}  {class}", n + 1), right: info.clone(), col: MENU_TEXT },
            None => MenuRow { icon: None, label: format!("{}  Empty", n + 1), right: String::new(), col: MENU_GREY },
        })
        .collect();
    let (title, footer) = if t.screen == Screen::Load { (d.words.load_game.as_str(), "A/E load   B back") } else { ("Save in slot", "A/E choose   B back") };
    menu_frame(l, ui, f, title, footer, rows.len(), t.slot);
    menu_list(l, ui, f, &rows, Some(t.slot));
    if let Some(Some((class, _, detail))) = d.slots.get(t.slot) {
        let inset = f.border + f.pad;
        for (n, (s, col)) in std::iter::once((class, MENU_TITLE)).chain(detail.iter().map(|s| (s, MENU_TEXT))).enumerate() {
            l.line(s, f.detail[0] + inset, f.detail[1] + inset + n as f32 * ui.lh, inner_w(f, f.detail), ui.px, col);
        }
    }
}

/// The gift page: the gifts and the selected one's description and items.
fn gift_page(l: &mut Layers, ui: &opends::ui::Layout, f: &opends::ui::MenuFrame, t: &opends::title::Title, d: &TitleData) {
    let (px, lh) = (ui.px, ui.lh);
    let rows: Vec<MenuRow> = d.gifts.iter().map(|g| MenuRow::text(g.name.clone())).collect();
    menu_frame(l, ui, f, &d.words.select_gift, "A/E choose   B back", rows.len(), t.gift);
    menu_list(l, ui, f, &rows, Some(t.gift));
    if let Some(g) = d.gifts.get(t.gift) {
        let width = inner_w(f, f.detail);
        let mut lines: Vec<(String, [f32; 4])> = vec![(g.name.clone(), MENU_TITLE)];
        for s in &g.text {
            lines.extend(wrap_w(Face::Menu, s, width, px).into_iter().map(|w| (w, MENU_TEXT)));
        }
        lines.push((String::new(), MENU_TEXT));
        lines.extend(g.items.iter().map(|s| (s.clone(), MENU_DIM)));
        let inset = f.border + f.pad;
        let fit = ((f.detail[3] - f.detail[1] - 2.0 * inset) / lh).floor().max(1.0) as usize;
        for (n, (s, col)) in lines.iter().take(fit).enumerate() {
            l.line(s, f.detail[0] + inset, f.detail[1] + inset + n as f32 * lh, width, px, *col);
        }
    }
}

/// The title's pictures and text for its current page.
/// DS1's title (menu.drb T00-00, part 1 0:00): the logo with the PC edition's "PREPARE TO DIE
/// EDITION" (its Title03 sprites), PRESS START BUTTON or the entries in its rows 2.. with the
/// ink on the selected one, and the copyright strip. False without the layout.
/// A class's starting gear on the Create page's grid (CharaInitParam row `class`): icon ids per
/// [`opends::equip::GRID`] cell (its quick items stay empty, as in part 1 at 0:12).
fn create_kit(gp: &GameParams, class: i64) -> [[Option<i64>; 7]; 3] {
    use opends::equip::Cell;
    use opends::inventory::ItemKind;
    let female = opends::equip::is_female(gp, class);
    let ids = opends::equip::init_ids(gp, class);
    let ammo = opends::equip::init_ammo(gp, class);
    let mut out = [[None; 7]; 3];
    for (r, row) in opends::equip::GRID.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let (kind, id) = match *cell {
                Cell::Slot(s) => (opends::equip::slot_kind(s), ids[s]),
                Cell::Arrow(k) => (ItemKind::Weapon, ammo[k].0),
                Cell::Bolt(k) => (ItemKind::Weapon, ammo[2 + k].0),
                Cell::Quick(_) => continue,
            };
            if id > 0 && !opends::equip::is_bare(match *cell { Cell::Slot(s) => s, _ => usize::MAX }, id) {
                out[r][c] = opends::icons::icon_id(gp, kind, id, female);
            }
        }
    }
    out
}

/// DS1's Create Character page (menu.drb T02 as placed; part 1, 0:04-0:50): the parchment
/// headed "Create Character" with the field's help line, T02-02's field box (Name, Sex,
/// Class, Gift, Physique, Face, Hair, Color, ACCEPT dimmed until a class and a gift are
/// chosen, Customize) with the ink on the field, its stats panel (the class under the cursor:
/// Level, the eight attributes, Humanity), T02-00's grid of the class's starting gear, the
/// model's frame (no model drawn yet), and over it T02-01's parchment list of classes or gifts
/// with the highlighted one's description. False without the layout.
fn drb_create(l: &mut Layers, t: &opends::title::Title, d: &TitleData, w: u32, h: u32) -> bool {
    use opends::drb::Shape;
    use opends::title::Screen;
    let v = drb_dialog("T02");
    if el(v, "T02-02/cursor0_0").is_none() || el(v, "T02-01/select_pop_up").is_none() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    let px = xf.px();
    let o = [0.0; 2];
    let text = |p: &opends::drb::Placed| matches!(p.shape, Shape::Text { .. } | Shape::Other(_));
    for p in v.iter().filter(|p| p.path.starts_with("BG/") && !text(p)) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let Some(p) = el(v, "BG/T02_category_name/text_param_title") {
        l.drb_text(p, &xf, o, &d.words.create);
    }
    l.text_box(&d.words.help[t.field], xf.rect([181.0, 91.0, 818.0, 119.0]), px * 0.9, 0, MENU_TEXT);
    // The model's frame (the model itself isn't drawn yet).
    for p in v.iter().filter(|p| p.path.starts_with("T02-00/object1/") && !text(p)) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    // The field box.
    for p in v.iter().filter(|p| ["T02-02/T02_frame_profil/", "T02-02/T02_text_frame_", "T02-02/metalplate_"].iter().any(|s| p.path.starts_with(s)) && !text(p)) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    if let (Some(ink), Some(row)) = (el(v, "T02-02/cursor/cursor_ink_0_0"), el(v, &format!("T02-02/cursor{}_0", t.field))) {
        l.drb(ink, xf.rect(row.rect), 1.0);
    }
    for (path, field) in [("text_sex", 1), ("text_architype", 2), ("text_present", 3), ("text_faceedit", 4), ("text_face", 5), ("text_hair", 6), ("text_color", 7), ("text_custom", 8), ("text_apply", 9)] {
        if let Some(p) = el(v, &format!("T02-02/{path}")) {
            l.drb_text(p, &xf, o, &d.words.fields[field]);
        }
    }
    // The name, centred in the Name bar, a "_" after it while typing (part 1, 0:06-0:13).
    if let Some(p) = el(v, "T02-02/text_param_name") {
        let typing = t.screen == Screen::Name;
        if typing || !t.name.is_empty() {
            l.drb_text(p, &xf, o, &if typing { format!("{}_", t.name) } else { t.name.clone() });
        }
    }
    let class = d.classes.get(t.class);
    if let (Some(c), Some(p), true) = (class, el(v, "T02-02/text_param_architype"), t.chosen[0] || t.screen == Screen::Class) {
        l.drb_text(p, &xf, o, &c.name);
    }
    if let (Some(g), Some(p), true) = (d.gifts.get(t.gift), el(v, "T02-02/text_param_present"), t.chosen[1] || t.screen == Screen::Gift) {
        l.drb_text(p, &xf, o, &g.name);
    }
    if !t.can_accept() {
        l.drb_at(v, "T02-02/grayout9_0", &xf, 1.0);
    }
    // The stats panel: the class under the cursor (Warrior until one is chosen).
    for p in v.iter().filter(|p| p.path.starts_with("T02-02/T02_frame/") && !text(p)) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    l.drb_at(v, "T02-02/icon_10", &xf, 1.0);
    if let Some(c) = class {
        let names = ["Vitality", "Attunement", "Endurance", "Strength", "Dexterity", "Resistance", "Intelligence", "Faith"];
        let rows = ["name0", "name1", "name2", "name12", "name13", "name3", "name4", "name14"];
        for (k, (row, name)) in rows.iter().zip(names).enumerate() {
            if let Some(p) = el(v, &format!("T02-02/T02_frame/T02_frame_text/text_param-{row}")) {
                l.drb_text(p, &xf, o, name);
            }
            if let Some(p) = el(v, &format!("T02-02/T02_frame/text_param{k}")) {
                l.drb_text(p, &xf, o, &c.progress.attrs[k].to_string());
            }
        }
        for (label, value, name, n) in [("T02-02/text_param-name1", "T02-02/text_param10", "Level", c.progress.level), ("T02-02/T02_frame/T02_frame_text/text_param-name7", "T02-02/T02_frame/text_param9", "Humanity", c.progress.humanity)] {
            if let Some(p) = el(v, label) {
                l.drb_text(p, &xf, o, name);
            }
            if let Some(p) = el(v, value) {
                l.drb_text(p, &xf, o, &n.to_string());
            }
        }
    }
    // The gear grid: the class's starting pieces (and the gift's ring) on their plates.
    let mut kit = d.kits.get(t.class).copied().unwrap_or_default();
    if let (Some(Some(ring)), true) = (d.gift_rings.get(t.gift), t.chosen[1] || t.screen == Screen::Gift) {
        if let Some(slot) = kit[2][4..6].iter().position(|c| c.is_none()) {
            kit[2][4 + slot] = Some(*ring);
        }
    }
    for (r, row) in kit.iter().enumerate() {
        for (c, icon) in row.iter().enumerate() {
            let Some(b) = el(v, &format!("T02-00/T02_equip_list/button{r}_{c}")) else { continue };
            let [x0, y0, x1, y1] = b.rect;
            if let Some(plate) = el(v, &format!("T02-00/T02_equip_list/button{r}_{c}/icon_plate_0")) {
                l.drb(plate, xf.rect([x0 - 4.0, y1 - 8.0, x1 + 4.0, y1 + 4.0]), 1.0);
            }
            if let Some(i) = icon {
                l.icons.push((*i, xf.rect([x0 - 3.0, y0 - 4.0, x1 + 3.0, y1 + 2.0]), [1.0; 4]));
            }
        }
    }
    if let Some(r) = el(v, "BG/text_key-guide").map(|p| p.rect).or(Some([99.0, 639.0, 1187.0, 667.0])) {
        let g = guide(&[(Btn::DpadUD, "Select"), (Btn::A, "Edit"), (Btn::B, "Back")]);
        l.text_box(&g, xf.rect(r), px * 0.9, 0, MENU_TEXT);
    }
    // The list over it.
    let (names, caption, sel): (Vec<&str>, String, usize) = match t.screen {
        Screen::Class => (d.classes.iter().map(|c| c.name.as_str()).collect(), class.map(|c| c.text.join(" ")).unwrap_or_default(), t.class),
        Screen::Gift => (d.gifts.iter().map(|g| g.name.as_str()).collect(), d.gifts.get(t.gift).map(|g| g.text.join(" ")).unwrap_or_default(), t.gift),
        _ => return true,
    };
    let mut q = Layers::default();
    q.drb_at(v, "T02-01/select_pop_up", &xf, 1.0);
    let bottom = 155.0 + 30.0 * names.len() as f32;
    for p in v.iter().filter(|p| p.path.starts_with("T02-01/") && !text(p) && p.path != "T02-01/select_pop_up" && !p.path.contains("cursor") && p.rect[1] < bottom) {
        q.drb(p, xf.rect(p.rect), 1.0);
    }
    if let (Some(ink), Some(row)) = (el(v, "T02-01/cursor/cursor_ink_0_0"), el(v, &format!("T02-01/cursor{sel}_0"))) {
        q.drb(ink, xf.rect(row.rect), 1.0);
    }
    // Dark ink on the parchment, the selected one light on its bar (part 1, 0:18).
    for (k, n) in names.iter().enumerate() {
        if let Some(p) = el(v, &format!("T02-01/text_param-name{k}")) {
            q.text_box(n, xf.rect(p.rect), px, 1, if k == sel { MENU_TEXT } else { [0.16, 0.12, 0.08, 1.0] });
        }
    }
    if let Some(p) = el(v, "T02-01/caption") {
        let r = xf.rect(p.rect);
        for (i, s) in wrap_w(Face::Menu, &caption, r[2] - r[0], px * 0.85).iter().enumerate() {
            q.text(s, r[0], r[1] + i as f32 * px * 0.85 * opends::font::HEIGHT * 1.25, px * 0.85, [0.16, 0.12, 0.08, 1.0]);
        }
    }
    l.over = Some(Box::new(q));
    true
}

fn drb_title(l: &mut Layers, t: &opends::title::Title, d: &TitleData, time: f32, w: u32, h: u32) -> bool {
    use opends::title::{Entry, Screen};
    let v = drb_dialog("T00-00");
    if el(v, "button2_0").is_none() || el(v, "Title03/title1").is_none() {
        return false;
    }
    let xf = Xf::new(w, h, Anchor::Middle);
    // The logo and subtitle (the English menu_local's Title texture: "PREPARE TO DIE(TM)
    // EDITION").
    for p in v.iter().filter(|p| p.path.starts_with("Title03/")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    // The PC's copyright strip (the English menu_local's Menu14).
    for p in v.iter().filter(|p| p.path.starts_with("copyright")) {
        l.drb(p, xf.rect(p.rect), 1.0);
    }
    match t.screen {
        Screen::PressStart => {
            if let Some(p) = el(v, "text_press_start_button/text_press_start_button") {
                // Pulses like DS1's prompt.
                let a = 0.55 + 0.45 * (time * 2.5).sin().abs();
                let (align, scale) = drb_font(p);
                l.text_box(&d.words.press_start, xf.rect(p.rect), xf.px() * scale, align, [MENU_TEXT[0], MENU_TEXT[1], MENU_TEXT[2], a]);
            }
        }
        _ => {
            for (k, e) in t.entries().iter().enumerate() {
                let row = k + 2;
                if k == t.sel {
                    if let (Some(ink), Some(c)) = (el(v, "cursor/cursor_ink_0_0"), el(v, &format!("cursor{row}_0"))) {
                        l.drb(ink, xf.rect(c.rect), 1.0);
                    }
                }
                let label = match e {
                    Entry::NewGame => &d.words.new_game,
                    Entry::LoadGame => &d.words.load_game,
                    Entry::Quit => &d.words.quit,
                };
                if let Some(p) = el(v, &format!("button{row}_0")) {
                    l.drb_text(p, &xf, [0.0; 2], label);
                }
            }
        }
    }
    true
}

fn title_rects(t: &opends::title::Title, d: &TitleData, time: f32, w: u32, h: u32) -> Vec<Layers> {
    use opends::title::{Entry, Screen};
    use opends::ui::{Layout, MenuFrame};
    let ui = Layout::new(w, h);
    let (px, lh) = (ui.px, ui.lh);
    let (mut l, mut top) = (Layers::default(), Layers::default());
    let centre = |l: &mut Layers, s: &str, y: f32, col: [f32; 4]| {
        let s = clip_w(s, ui.w * 0.95, px);
        l.text(&s, ((ui.w - tw(&s, px)) / 2.0).round(), y.round(), px, col);
    };
    if matches!(t.screen, Screen::PressStart | Screen::Main) && drb_title(&mut l, t, d, time, w, h) {
        return vec![l, top];
    }
    if matches!(t.screen, Screen::Create | Screen::Class | Screen::Gift | Screen::NamePrompt | Screen::Name | Screen::NameRequired) && drb_create(&mut l, t, d, w, h) {
        // The name's boxes over the page, as Level Up's (part 1, 0:05.2: the same place).
        let xf = Xf::new(w, h, Anchor::Middle);
        match t.screen {
            Screen::NamePrompt => drb_notice(&mut top, &xf, &d.words.enter_name),
            Screen::NameRequired => drb_notice(&mut top, &xf, &d.words.name_required),
            _ => {}
        }
        return vec![l, top];
    }
    if matches!(t.screen, Screen::PressStart | Screen::Main) {
        if let Some(((lw, lh_), (sw, sh))) = d.logo {
            // Whole-texel steps keep the low-res look crisp: half size at 640x480.
            let fit = (ui.w * 0.95 / lw).min(ui.h * 0.3 / lh_);
            let k = if fit >= 1.0 { fit.floor() } else { 1.0 / (1.0 / fit).ceil() };
            let (x0, y0) = (((ui.w - lw * k) / 2.0).round(), (ui.h * 0.16).round());
            l.icons.push((LOGO_KEY, [x0, y0, x0 + lw * k, y0 + lh_ * k], [1.0; 4]));
            let (sx1, sy0) = (x0 + lw * k, y0 + lh_ * k);
            l.icons.push((SUBTITLE_KEY, [sx1 - sw * k, sy0, sx1, sy0 + sh * k], [1.0; 4]));
        } else {
            centre(&mut l, "DARK SOULS", ui.h * 0.25, MENU_TITLE);
        }
    }
    match t.screen {
        Screen::PressStart => {
            // Pulses like DS1's prompt.
            let a = 0.55 + 0.45 * (time * 2.5).sin().abs();
            centre(&mut l, &d.words.press_start, ui.h * 0.72, [MENU_TEXT[0], MENU_TEXT[1], MENU_TEXT[2], a]);
        }
        Screen::Main => {
            let entries = t.entries();
            let y0 = ui.h * 0.62;
            for (i, e) in entries.iter().enumerate() {
                let label = match e {
                    Entry::LoadGame => d.words.load_game.as_str(),
                    Entry::NewGame => d.words.new_game.as_str(),
                    Entry::Quit => "QUIT",
                };
                let y = y0 + i as f32 * lh * 1.4;
                let on = i == t.sel;
                if on {
                    let half = (tw(label, px) + 4.0 * ui.cw) / 2.0;
                    let r = [ui.w / 2.0 - half, y - 2.0 * px, ui.w / 2.0 + half, y + lh - px];
                    if !l.drb_fit("cursor01", r, 1.0) {
                        l.below.push((r, MENU_SEL));
                    }
                }
                centre(&mut l, label, y, if on { MENU_TITLE } else { MENU_DIM });
            }
            centre(&mut l, "A/E select   B/Esc back", ui.h - ui.margin() - lh, MENU_GREY);
        }
        Screen::Create | Screen::Class | Screen::Gift | Screen::NamePrompt | Screen::Name | Screen::NameRequired | Screen::Load | Screen::Slot | Screen::Confirm => {
            let f = MenuFrame::full(&ui, false, false);
            match t.screen {
                Screen::Create | Screen::Class | Screen::NamePrompt | Screen::Name | Screen::NameRequired => class_page(&mut l, &ui, &f, t, d),
                Screen::Gift => gift_page(&mut l, &ui, &f, t, d),
                _ => slot_page(&mut l, &ui, &f, t, d),
            }
            if t.screen == Screen::Confirm {
                // Over the slot page, text included.
                let l = &mut top;
                let bak = format!("as slot{}.bak.", t.slot + 1);
                let first = format!("Overwrite slot {}?", t.slot + 1);
                let lines = [first.as_str(), "The old save is kept", bak.as_str()];
                let bw = (lines.iter().map(|s| tw(s, px)).fold(0.0, f32::max) + 4.0 * ui.cw).round();
                let bh = (lines.len() as f32 + 4.0) * lh;
                let (x0, y0) = (((ui.w - bw) / 2.0).round(), ((ui.h - bh) / 2.0).round());
                l.panel([x0, y0, x0 + bw, y0 + bh], f.border, MENU_EDGE, [0.02, 0.02, 0.025, 0.97]);
                for (i, s) in lines.iter().enumerate() {
                    centre(l, s, y0 + lh * (0.8 + i as f32), MENU_TEXT);
                }
                for (i, s) in ["Yes", "No"].iter().enumerate() {
                    let y = y0 + lh * (lines.len() as f32 + 1.2 + i as f32);
                    let on = i == t.confirm;
                    let r = [x0 + 2.0 * ui.cw, y - px, x0 + bw - 2.0 * ui.cw, y + lh - 2.0 * px];
                    if on && !l.drb_fit("cursor01", r, 1.0) {
                        l.below.push((r, MENU_SEL));
                    }
                    centre(l, s, y, if on { MENU_TITLE } else { MENU_DIM });
                }
            }
        }
    }
    vec![l, top]
}

/// Window, shaders and input devices shared by every map session.
struct Gpu<'a> {
    window: &'a sdl2::video::Window,
    prog: &'a Prog,
    sprog: &'a Prog,
    hud: &'a Hud,
    hud_icons: &'a std::cell::RefCell<HudIcons>,
    pads: &'a Vec<sdl2::controller::GameController>,
    audio: &'a std::cell::RefCell<opends::audio::Audio>,
    /// DS1's shadow map (None: no shadows).
    shadows: Option<&'a ShadowMap>,
}

/// A map's heavy, thread-safe half of loading: the scene plus its neighbours' border
/// collision, the collider, params and character models. For the seamless world it is built
/// on a worker thread while the hero walks towards a map border ([`Prefetch`]); otherwise
/// `run_map` builds it on arrival. The world, Lua AI, talk and events are built on the main
/// thread (Lua values are not `Send`).
struct Prepared {
    scene: Scene,
    /// Own triangles come first in the collider; then each neighbour's border triangles.
    own_tris: usize,
    neighbors: Vec<(String, std::ops::Range<usize>)>,
    collider: Collider,
    lib: Library,
    gp: GameParams,
    models: Models,
}

/// Loads `map` up to the characters. `near` (prefetch): also load the hero's model and the
/// models of the enemies nearest this point, the predicted arrival; `load_characters` loads
/// whatever is missing once the real arrival is known.
fn prepare(vfs: &Vfs, args: &Args, map: &str, near: Option<[f32; 3]>) -> Result<Prepared, String> {
    let t0 = Instant::now();
    let tag = if near.is_some() { "prefetch " } else { "" };
    let mut lap = Instant::now();
    let mut mark = |what: &str| {
        eprintln!("phase {tag}{what}: {:.2}s", lap.elapsed().as_secs_f32());
        lap = Instant::now();
    };
    eprintln!("{tag}Loading {} ({} quality) ...", map, if args.low { "low" } else { "high" });
    let mut opts = if args.low { Options::low(args.tex) } else { Options::high(args.tex) };
    opts.objects = args.objects;
    opts.cache_dir = args.cache.clone().map(Into::into);
    let mut scene = Scene::load(vfs, map, &opts).map_err(|e| e.to_string())?;
    eprintln!(
        "{tag}Loaded in {:.1}s: {} tris, {} batches, {} materials, {} objects",
        t0.elapsed().as_secs_f32(),
        scene.tris.len(),
        scene.batches.len(),
        scene.materials.len(),
        scene.objects
    );
    mark("scene");
    // Neighbouring maps' collision near the ConnectCollision areas: walkable border and
    // the "which map am I in" test.
    let border = opends::map::neighbor_collision(vfs, &scene.connects, 30.0);
    let seam = opends::map::seam_floor(vfs, map, &scene.tris, &scene.connects, &border);
    logln!("{tag}{} seam floor tris", seam.len());
    scene.tris.extend(seam);
    let own_tris = scene.tris.len();
    let mut neighbors = Vec::new();
    for (m, t) in border {
        let start = scene.tris.len();
        scene.tris.extend(t);
        logln!("{tag}neighbour {m}: {} border tris", scene.tris.len() - start);
        neighbors.push((m, start..scene.tris.len()));
    }
    scene.hit_materials.resize(scene.tris.len(), u32::MAX);
    mark("neighbour collision");
    let collider = Collider::new(scene.tris.clone(), 8.0);
    opends::map::validate_ladders(&mut scene.ladders, &collider);
    mark("collider");
    let lib = Library::load(vfs);
    mark("mtd library");
    let gp = GameParams::load(vfs).unwrap_or_else(|e| {
        eprintln!("GameParam unavailable ({e}); using default stats");
        GameParams::default()
    });
    mark("params");
    let mut models = Models::new();
    if let Some(at) = near {
        if !args.first_person && args.class > 0 {
            let hero = hero_loadout(vfs, &gp, args.class).and_then(|l| Character::load_player(vfs, &l, &lib, args.chr_tex));
            models.insert(HERO_KEY.into(), hero.ok().map(|c| (c, Vec::new())));
        }
        for s in nearest_spawns(&scene, at, args.max_enemies) {
            let key = model_key(s);
            if !models.contains_key(&key) {
                let m = load_model(vfs, &gp, &lib, args, s);
                models.insert(key, m);
            }
        }
        mark("character models");
    }
    Ok(Prepared { scene, own_tris, neighbors, collider, lib, gp, models })
}

/// A summon sign's glow: half its width on the ground (m) and its colour (DS1's golden signs).
const SIGN_HALF: f32 = 0.75;
const SIGN_GOLD: [f32; 3] = [1.0, 0.78, 0.38];

/// Switch to another neighbour's prefetch once its border is this much nearer.
const PREFETCH_SWITCH: f32 = 10.0;

/// A neighbouring map loading ahead on a worker thread (the seamless world).
struct Prefetch {
    map: String,
    started: Instant,
    handle: Option<std::thread::JoinHandle<Result<Prepared, String>>>,
    /// The worker's result once [`Prefetch::poll`] has collected it.
    ready: Option<Result<Prepared, String>>,
}

impl Prefetch {
    /// Keeps `slot` loading the neighbouring map whose border floor (its border triangles in
    /// `tris`, see `neighbors`) is nearest the hero, once within [`PREFETCH_DIST`].
    /// ConnectCollision boxes overlap too much to tell (one box is listed for two maps).
    /// `came_from` wins anything less than 1 m nearer. A running prefetch is kept until another
    /// border is [`PREFETCH_SWITCH`] nearer or its own is out of range; the replaced thread is
    /// detached and its map dropped when it finishes.
    /// `standing`: the maps the collision under the hero connects to (DS1 has them loaded
    /// there however far the border is, as along the bridge from Sen's Fortress to the Parish).
    fn update(slot: &mut Option<Prefetch>, tris: &[Tri], neighbors: &[(String, std::ops::Range<usize>)], came_from: &str, pos: [f32; 3], standing: &[String], vfs: &Arc<Vfs>, args: &Args) {
        if !args.prefetch {
            return;
        }
        let near = opends::map::border_distances(tris, neighbors, pos);
        let eligible = |m: &str, d: f32| d < PREFETCH_DIST || standing.iter().any(|s| s == m);
        let rank = |m: &str, d: f32| d - if m == came_from { 1.0 } else { 0.0 };
        let Some(&(best, d, at)) = near.iter().filter(|n| eligible(n.0, n.1)).min_by(|a, b| rank(a.0, a.1).total_cmp(&rank(b.0, b.1))) else {
            return;
        };
        if let Some(cur) = slot {
            let cur_d = near.iter().find(|n| n.0 == cur.map).map_or(f32::MAX, |n| n.1);
            if cur.map == best || (eligible(&cur.map, cur_d) && cur_d < d + PREFETCH_SWITCH) {
                return;
            }
        }
        let (vfs, args, next) = (vfs.clone(), args.clone(), best.to_string());
        let spawned = std::thread::Builder::new().name("prefetch".into()).spawn(move || prepare(&vfs, &args, &next, Some(at)));
        match spawned {
            Ok(handle) => {
                logln!("prefetch: {best} ({d:.0} m from its border; {near:?})");
                *slot = Some(Prefetch { map: best.to_string(), started: Instant::now(), handle: Some(handle), ready: None });
            }
            Err(e) => logln!("prefetch: no thread ({e})"),
        }
    }

    /// Blocks until the worker is done (harness shots: the frames run faster than real time).
    fn wait(&mut self) {
        if let (None, Some(h)) = (&self.ready, self.handle.take()) {
            self.ready = Some(h.join().unwrap_or_else(|_| Err("panicked".into())));
        }
    }

    /// The prepared map if the worker has finished (without waiting), collected once.
    fn poll(&mut self) -> Option<&Prepared> {
        if self.ready.is_none() && self.handle.as_ref().is_some_and(|h| h.is_finished()) {
            let h = self.handle.take()?;
            self.ready = Some(h.join().unwrap_or_else(|_| Err("panicked".into())));
        }
        self.ready.as_ref()?.as_ref().ok()
    }

    /// The prepared map, waiting for the worker if it isn't done yet; `None` if it failed.
    fn take(mut self) -> Option<Prepared> {
        let t = Instant::now();
        let ready = self.ready.is_some() || self.handle.as_ref().is_some_and(|h| h.is_finished());
        let r = match (self.ready.take(), self.handle.take()) {
            (Some(r), _) => Ok(r),
            (None, Some(h)) => h.join(),
            (None, None) => Ok(Err("no worker".into())),
        };
        match r {
            Ok(Ok(p)) => {
                eprintln!("prefetch {}: {} (started {:.1}s before, waited {:.2}s)", self.map, if ready { "ready" } else { "joined" }, self.started.elapsed().as_secs_f32() - t.elapsed().as_secs_f32(), t.elapsed().as_secs_f32());
                Some(p)
            }
            Ok(Err(e)) => {
                eprintln!("prefetch {} failed ({e}); loading it now", self.map);
                None
            }
            Err(_) => {
                eprintln!("prefetch {} panicked; loading it now", self.map);
                None
            }
        }
    }
}

/// What survives a map change: the destination and the player's state.
#[derive(Default)]
struct Carry {
    map: String,
    /// Arrival position and facing (map borders keep world coordinates).
    arrive: Option<([f32; 3], f32)>,
    /// Arrival region entity (event warps).
    region: Option<i64>,
    /// Hero state from the previous map.
    state: Option<HeroState>,
    /// Screenshot runs: input for the next session (the trip already happened).
    shot_input: Option<String>,
    /// The neighbour loading ahead, used if it is the destination.
    prefetched: Option<Prefetch>,
    /// The map left behind (the likeliest next trip: walking back).
    came_from: String,
    /// `--at`: the hero was placed on purpose, so the map's opening scripts may not warp him
    /// (the Asylum's intro puts a new hero in the cell).
    placed: bool,
    /// Cutscenes to play on arrival (a scripted warp's scene plays in its destination).
    cutscenes: Vec<i64>,
    /// A respawn after death: the arrival's place shows no name.
    respawned: bool,
}

/// Write the autosave at least this often while playing.
const AUTOSAVE_EVERY: Duration = Duration::from_secs(120);

/// Autosave. Each second, while the hero could resume there (alive, on the ground), it takes a
/// snapshot; it writes the snapshot after a bonfire rest, a map change, every
/// [`AUTOSAVE_EVERY`] and on quit.
struct Saver {
    /// The save files offered: the four slots, or just `--save`'s file; none when not saving.
    slots: Vec<std::path::PathBuf>,
    /// The slot in play.
    path: Option<std::path::PathBuf>,
    /// Play time before this session (from the save) and when the session's clock started.
    played: f64,
    clock: Instant,
    snap: Option<Save>,
    snapped: Instant,
    written: Instant,
    /// Write at the next snapshot, and why.
    pending: Option<&'static str>,
}

impl Saver {
    fn new(args: &Args) -> Saver {
        let slots: Vec<std::path::PathBuf> = match (&args.save, args.no_save) {
            (_, true) => Vec::new(),
            (Some(p), _) => vec![p.into()],
            // Screenshot and bench runs leave the player's saves alone (unless pointed at a
            // folder with $OPENDS_SAVE_DIR).
            (None, _) if (args.screenshot.is_some() || args.bench > 0) && std::env::var_os("OPENDS_SAVE_DIR").is_none() => Vec::new(),
            (None, _) => {
                let dir = opends::save::default_dir();
                if let Some(n) = opends::save::migrate(&dir) {
                    eprintln!("The save moved into slot {} ({})", n + 1, opends::save::slot_path(&dir, n).display());
                }
                (0..opends::save::SLOTS).map(|n| opends::save::slot_path(&dir, n)).collect()
            }
        };
        let path = slots.get(args.slot).or(slots.first()).cloned();
        Saver { slots, path, played: 0.0, clock: Instant::now(), snap: None, snapped: Instant::now(), written: Instant::now(), pending: None }
    }

    /// Plays in slot `n` from now on.
    fn choose(&mut self, n: usize) {
        if let Some(p) = self.slots.get(n) {
            self.path = Some(p.clone());
        }
    }

    /// A game starts: `played` seconds so far.
    fn start_clock(&mut self, played: f64) {
        self.played = played;
        self.clock = Instant::now();
    }

    fn capture(&self, map: &str, world: &World, flags: &opends::talk::Flags, class: i32) -> Option<Save> {
        let mut s = Save::capture(map, world, flags, class)?;
        s.playtime = self.played + self.clock.elapsed().as_secs_f64();
        Some(s)
    }

    /// Per frame: snapshot when due and safe, write when due.
    /// `riding`: the hero stands on a moving lift ([`opends::mapevent::Host::riding`]); no
    /// snapshot then, so a resume never starts mid-shaft.
    fn update(&mut self, map: &str, world: &World, flags: &opends::talk::Flags, class: i32, riding: bool) {
        if self.path.is_none() || (self.pending.is_none() && self.snapped.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let Some((_, h)) = &world.hero else { return };
        if h.dead() || !h.body.grounded || riding {
            return;
        }
        self.snap = self.capture(map, world, flags, class);
        self.snapped = Instant::now();
        if let Some(why) = self.pending.take() {
            self.write(why);
        } else if self.written.elapsed() >= AUTOSAVE_EVERY {
            self.write("autosave");
        }
    }

    /// Leaving the game: a last snapshot (a dead hero as the respawn will leave him; one in
    /// mid-air keeps the last one on the ground), then write.
    fn finish(&mut self, map: &str, world: &World, flags: &opends::talk::Flags, class: i32, why: &str) {
        if self.path.is_none() {
            return;
        }
        if world.hero.as_ref().is_some_and(|(_, h)| h.dead() || h.body.grounded) {
            self.snap = self.capture(map, world, flags, class);
        }
        self.write(why);
    }

    fn write(&mut self, why: &str) {
        let (Some(p), Some(s)) = (&self.path, &self.snap) else { return };
        match s.write(p) {
            Ok(()) => eprintln!("saved ({why}): {} at {:?}, {} flags -> {}", s.map, s.pos, s.flags.len(), p.display()),
            Err(e) => eprintln!("SAVE FAILED ({why}) to {}: {e}", p.display()),
        }
        self.written = Instant::now();
    }
}

/// The first session of a loaded game: the saved map, with the hero where he stood.
fn resume(s: Save) -> Carry {
    let state = HeroState {
        home: s.home,
        effects: None,
        progress: s.progress,
        inventory: opends::inventory::Inventory::from_items(s.inventory),
        equipment: opends::equip::Equipment {
            ids: s.equipment,
            items: s.items,
            quick: s.quick,
            ammo: s.ammo,
            spells: s.spells.map(|x| x.0).unwrap_or([-1; opends::equip::SPELL_SLOTS]),
            spell: s.spells.map(|x| x.1).unwrap_or(0),
            casts: s.spells.map(|x| x.2).unwrap_or_default(),
        },
        flags: s.flags.into_iter().collect(),
        hp: s.hp,
        estus: s.estus,
        estus_max: s.estus_max,
        deaths: s.deaths,
        cam: s.cam,
        motion: None,
        fill_items: s.fill_items,
        fill_spells: s.spells.is_none(),
    };
    Carry { map: s.map, arrive: Some((s.pos, s.facing)), state: Some(state), ..Default::default() }
}

struct HeroState {
    home: Option<opends::game::Home>,
    /// Active SpEffects and status gauges (poison keeps ticking across a map border); none
    /// from a save.
    effects: Option<opends::speffect::Effects>,
    progress: opends::progress::Progress,
    inventory: opends::inventory::Inventory,
    equipment: opends::equip::Equipment,
    flags: opends::talk::Flags,
    hp: f32,
    estus: u32,
    estus_max: u32,
    deaths: u32,
    cam: (f32, f32),
    /// Crossing into a neighbouring map: what the hero was doing, so a run goes on without a
    /// restart: changing maps doesn't jolt the hero.
    motion: Option<Motion>,
    /// A save from before the usable-item slots: fill the free ones from the goods carried.
    fill_items: bool,
    /// A save from before spells: the class's own, full.
    fill_spells: bool,
}

/// The hero's locomotion carried over a map change: action, clip (by name: the new map's hero
/// model numbers its clips anew), clip time, and a fog-gate walk under way.
#[derive(Debug, Clone)]
struct Motion {
    action: opends::actor::Action,
    clip: String,
    time: f32,
    rate: f32,
    fog_walk: Option<([f32; 2], f32)>,
}

impl Motion {
    /// Walking on into a neighbour (not a warp or a respawn): keep the stride going.
    fn carry(next: &mut Carry, world: &World, chars: &[GpuChar]) {
        if let (Some(st), Some((ci, h)), true) = (&mut next.state, &world.hero, next.arrive.is_some() && next.region.is_none()) {
            st.motion = chars.get(*ci).and_then(|c| Motion::of(h, &c.chr));
        }
    }

    fn of(h: &opends::actor::Hero, chr: &Character) -> Option<Motion> {
        use opends::actor::Action;
        if !matches!(h.action, Action::Idle | Action::Walk | Action::Run | Action::Sprint) {
            return None;
        }
        let clip = chr.anims.clip_names.get(h.anim.clip)?.clone();
        Some(Motion { action: h.action, clip, time: h.anim.time, rate: h.anim.rate, fog_walk: h.fog_walk })
    }

    fn apply(&self, h: &mut opends::actor::Hero, chr: &mut Character) {
        if let Some(k) = chr.anims.get(&self.clip) {
            logln!("map change: hero keeps {:?} ({} at {:.2} s)", self.action, self.clip, self.time);
            h.anim.play(k, true, 0.0);
            h.anim.time = self.time;
            h.anim.rate = self.rate;
            h.action = self.action;
        }
        h.fog_walk = self.fog_walk;
    }
}

#[allow(clippy::too_many_arguments)]
/// Plays one map until the hero travels to another (`Some`) or the game stops (`None`;
/// `quit_to_title` when Quit Game was chosen in the Start menu).
fn run_map(args: &Args, vfs: &Arc<Vfs>, gpu: &Gpu, events: &mut sdl2::EventPump, saver: &mut Saver, mut carry: Carry, quit_to_title: &mut bool) -> Option<Carry> {
    let (window, prog, sprog, hud, pads, shadow_fb) = (gpu.window, gpu.prog, gpu.sprog, gpu.hud, gpu.pads, gpu.shadows);
    let t0 = Instant::now();
    // Load phase timings (`phase <what>: <s>`), to see where a map change spends its time.
    let mut lap = Instant::now();
    let mut mark = |what: &str| {
        eprintln!("phase {what}: {:.2}s", lap.elapsed().as_secs_f32());
        lap = Instant::now();
    };
    let map = carry.map.clone();
    let came_from = std::mem::take(&mut carry.came_from);
    // The neighbour prefetched on the way here (another map's prefetch is dropped).
    let prefetched = carry.prefetched.take().filter(|p| p.map == map).and_then(Prefetch::take);
    let Prepared { mut scene, own_tris, neighbors, mut collider, lib, gp, mut models } = prefetched.unwrap_or_else(|| {
        prepare(vfs, args, &map, None).unwrap_or_else(|e| {
            eprintln!("Failed to load map: {e}");
            std::process::exit(1);
        })
    });
    mark("prepare");
    let first = carry.state.is_none();
    saver.pending = Some(if came_from.is_empty() { "start" } else { "map change" });
    if let Some((p, f)) = carry.arrive {
        scene.spawn = p;
        scene.spawn_yaw = f - std::f32::consts::PI;
    } else if let Some(r) = carry.region.and_then(|e| scene.regions.iter().find(|r| r.entity_id as i64 == e)) {
        scene.spawn = [r.pos[0], r.pos[1] + 0.3, r.pos[2]];
        scene.spawn_yaw = r.rot[1].to_radians();
    }
    let (mut cpu_chars, mut world) = load_characters(vfs, &scene, args, &lib, gp, &mut models);
    mark("characters");
    drop((lib, models));
    let mut prefetch: Option<Prefetch> = None;
    let mut neighbour: Option<Neighbour> = None;
    world.breakables = opends::dynamic::Breakable::from_scene(&scene.object_parts, &world.params);
    // The ground's materials (water slows, the swamp poisons), one per collider triangle.
    world.hit_materials = scene.hit_materials.clone();
    if std::env::var("OPENDS_NO_LUA_AI").is_err() {
        match opends::aigoal::AiScripts::load(vfs, &map) {
            Ok(mut ai) => {
                ai.regions = scene.regions.iter().filter(|r| r.entity_id > 0).map(|r| (r.entity_id, r.clone())).collect();
                let mut n = 0;
                for npc in &mut world.npcs {
                    npc.brain = ai.brain(npc.stats.battle_goal);
                    n += npc.brain.is_some() as usize;
                    if npc.brain.is_none() && npc.ai {
                        opends::logln!("{}: no Lua brain (battle goal {})", npc.name, npc.stats.battle_goal);
                    }
                }
                eprintln!("Lua AI: {} battle goals, {n} NPCs scripted", ai.battle.len());
                world.ai = Some(ai);
            }
            Err(e) => eprintln!("Lua AI unavailable ({e}); using the built-in fighter"),
        }
    }
    mark("lua ai");
    let mut talk = opends::talk::TalkSystem::load(vfs, &world.params, &map);
    talk.text.names = world.names.clone();
    mark("talk");
    world.map = map.clone();
    if let Some(st) = carry.state.take() {
        world.set_home(st.home);
        world.progress = st.progress;
        world.apply_progress();
        world.inventory = st.inventory;
        world.equipment = st.equipment;
        if st.fill_items {
            // As if picked up again: what DS1 auto-equips goes into the free slots.
            for it in world.inventory.items.clone() {
                world.auto_equip(it);
            }
        }
        if st.fill_spells {
            world.equipment.spells = opends::equip::init_spells(&world.params, args.class as i64);
            world.equipment.refill_spells(&world.params);
        }
        world.apply_equipment();
        world.deaths = st.deaths;
        world.respawns_seen = st.deaths;
        (world.cam_yaw, world.cam_pitch) = st.cam;
        if let Some((ci, h)) = &mut world.hero {
            h.hp = st.hp.clamp(1.0, h.max_hp);
            h.estus.max = st.estus_max;
            h.estus.charges = st.estus.min(st.estus_max);
            if let Some(e) = st.effects {
                h.effects = e;
            }
            if let (Some(m), Some(chr)) = (&st.motion, cpu_chars.get_mut(*ci)) {
                m.apply(h, chr);
            }
        }
        // Loading a save is a map load: DS1's temporary flags start cleared.
        talk.flags.extend(st.flags.into_iter().filter(|&(id, _)| !opends::event::temporary_flag(id)));
    }
    // `--giveall`: every item in the inventory, to try them on a boss. It only adds what the
    // hero lacks, so each new map's session can do it again.
    if args.giveall {
        give_all(&mut world, true);
    }
    // The model is built from the class's row: gear that differs (a save's, the Asylum start's
    // Straight Sword Hilt) dresses the hero in it.
    if world.equipment.ids != opends::equip::Equipment::from_class(&world.params, args.class as i64).ids {
        if let Some(ci) = world.hero.as_ref().map(|h| h.0) {
            if let Err(e) = world.rebuild_hero(vfs, &mut cpu_chars[ci], args.class, args.chr_tex) {
                eprintln!("hero model for {:?}: {e}", world.equipment.ids);
            }
        }
    }
    eprintln!("Talk: {} scripts, {} NPCs with talk ids", talk.scripts.len(), world.npcs.iter().filter(|n| n.stats.talk_id > 0 && talk.scripts.contains_key(&(n.stats.talk_id as i32))).count());
    // Map events: the map's script first (its ids win), then the shared common script.
    let mut scripts = Vec::new();
    if args.events {
        for p in [format!("/event/{}.emevd.dcx", map), "/event/common.emevd.dcx".to_string()] {
            match vfs.read(&p).and_then(opends::dcx::maybe_decompress).and_then(|d| opends::emevd::parse(&d)) {
                Ok(e) => scripts.push(e),
                Err(e) => logln!("events: {p}: {e}"),
            }
        }
        // Neighbours' lifts serving this map (`opends::guest`).
        scripts.extend(scene.guest_events.iter().cloned());
    }
    let mut vm = opends::event::Events::new(scripts);
    mark("emevd");
    let mut host = opends::mapevent::Host::new(&scene, &world.params, &map);
    // Woken after a death in another map: the place shows no name (before any event frame).
    host.ui.quiet_place = carry.respawned;
    eprintln!("Events: {} scripts, {} events, {} objacts, {} regions", vm.scripts.len(), vm.scripts.iter().map(|s| s.events.len()).sum::<usize>(), host.objacts.len(), host.regions.len());
    mark("events host");
    let mut navmesh = None;
    match opends::nav::NavMesh::load(vfs, &map) {
        Ok(nav) if !nav.tris.is_empty() => {
            let nav = std::sync::Arc::new(nav);
            for n in &mut world.npcs {
                n.nav = Some(nav.clone());
            }
            navmesh = Some(nav);
        }
        r => logln!("no navmesh ({:?}); NPCs chase in straight lines", r.err()),
    }

    // Scene textures, then fallbacks: grey diffuse, flat normal, black specular.
    mark("navmesh");
    let gl_tex: Vec<u32> = scene.textures.iter().map(|i| unsafe { upload_texture(Some(i), [0; 4], args.low) }).collect();
    let fb_diffuse = unsafe { upload_texture(None, [150, 150, 150, 255], false) };
    let fb_normal = unsafe { upload_texture(None, [128, 128, 255, 255], false) };
    let fb_black = unsafe { upload_texture(None, [0, 0, 0, 255], false) };
    let sign_tex = unsafe { upload_texture(Some(&sign_glow_image()), [0; 4], false) };
    let sign_quad = unsafe { upload_ground_quad(SIGN_HALF) };
    let flame_buf = unsafe { upload_flame_buffers() };
    let fire_tex: Vec<u32> = fire_images(vfs).iter().map(|i| unsafe { upload_texture(Some(i), [0; 4], args.low) }).collect();
    let tex_bytes: usize = scene.textures.iter().map(|i| i.w * i.h * if args.low { 2 } else { 4 }).sum();
    logln!("uploaded {} textures (~{:.1} MB before mipmaps)", gl_tex.len(), tex_bytes as f32 / 1048576.0);

    let batches: Vec<GpuBatch> = scene.batches.iter().map(|b| unsafe { upload_batch(b) }).collect();
    // Geometry and pixels now live on the GPU; release the CPU copies (matters with 1 GB RAM).
    // Breakable objects keep their original vertices for the collapse animation.
    let break_verts: Vec<Vec<(usize, u32, Vec<opends::map::Vertex>)>> = world
        .breakables
        .iter()
        .map(|b| scene.object_parts[b.part].verts.iter().map(|&(bi, s, n)| (bi, s, scene.batches[bi].verts[s as usize..(s + n) as usize].to_vec())).collect())
        .collect();
    mark("texture + batch upload");
    let mut break_done = vec![false; world.breakables.len()];
    let mut ev_geo = EventGeo { collision: opends::mapevent::EventCollision::new(&scene, &host), ..Default::default() };
    for o in host.event_objects() {
        let part = &scene.object_parts[o];
        ev_geo.verts.insert(o, part.verts.iter().map(|&(bi, s, n)| (bi, s, scene.batches[bi].verts[s as usize..(s + n) as usize].to_vec())).collect());
        if part.anim.is_some() {
            ev_geo.bones.insert(o, part.vert_bones.clone());
            if part.vert_skin.iter().any(|s| !s.is_empty()) {
                ev_geo.skin.insert(o, part.vert_skin.clone());
            }
        }
    }
    for b in &mut scene.batches {
        b.verts = Vec::new();
        b.indices = Vec::new();
    }
    scene.textures = Vec::new();

    // Skin/eye materials: white texture tinted with the (approximated) FaceGen colour.
    let white = unsafe { upload_texture(None, [255, 255, 255, 255], false) };
    let mut cpu_chars = cpu_chars;
    // Debug pose: (clip index, time) resolved before the characters move to the GPU.
    let shot_clip: Option<(usize, f32, String)> = args.shot_clip.as_ref().zip(world.hero.as_ref()).and_then(|(spec, (ci, _))| {
        let (name, t) = spec.split_once(':').unwrap_or((spec.as_str(), "0"));
        cpu_chars[*ci].anims.get(name).map(|i| (i, t.parse().unwrap_or(0.0), name.to_string()))
    });
    let mut chars: Vec<GpuChar> = cpu_chars.into_iter().map(|c| unsafe { upload_char(c, args.low, white, fb_diffuse) }).collect();
    let mut refs: Vec<&Character> = chars.iter().map(|g| &g.chr).collect();
    let mut drawn_hollow: Option<bool> = None;
    logln!("uploaded {} characters ({} skinned batches)", chars.len(), chars.iter().map(|c| c.batches.len()).sum::<usize>());

    // Opaque draw order: grouped by environment then material to minimise state changes.
    let mut opaque: Vec<usize> = (0..batches.len())
        .filter(|&i| !batches[i].sky && !scene.materials[batches[i].material].info.blend.is_blended())
        .collect();
    opaque.sort_by_key(|&i| (batches[i].env, batches[i].material));
    let blended: Vec<usize> = (0..batches.len())
        .filter(|&i| !batches[i].sky && scene.materials[batches[i].material].info.blend.is_blended())
        .collect();
    let sky: Vec<usize> = (0..batches.len()).filter(|&i| batches[i].sky).collect();
    let sky_center = {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &i in &sky {
            for k in 0..3 {
                lo[k] = lo[k].min(batches[i].lo[k]);
                hi[k] = hi[k].max(batches[i].hi[k]);
            }
        }
        [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5)
    };
    logln!("draw lists: {} opaque, {} blended, {} sky", opaque.len(), blended.len(), sky.len());

    let mut player = Player::new(scene.spawn);
    if let Some(c) = args.cam.filter(|_| first) {
        player.pos = [c[0], c[1] - opends::player::EYE, c[2]];
        player.yaw = c[3].to_radians();
        player.pitch = c[4].to_radians();
        if let Some((_, h)) = &mut world.hero {
            h.body.pos = player.pos;
            h.facing = player.yaw;
            world.cam_yaw = player.yaw;
            world.cam_pitch = player.pitch;
        }
    }
    let hero_spawn = world.hero.as_ref().map(|(_, h)| (h.body.pos, h.facing));
    if let Some(n) = args.focus.and_then(|i| world.npcs.get(i)) {
        // Look at the NPC from the most open of 8 directions, 3 m away at eye height.
        let c = [n.pos[0], n.pos[1] + 1.2, n.pos[2]];
        let (mut best, mut best_d) = (0.0f32, 0.0f32);
        for k in 0..8 {
            let a = n.facing + k as f32 * std::f32::consts::FRAC_PI_4;
            let d = collider.raycast(c, [a.sin(), 0.0, a.cos()], 3.5).map_or(3.5, |(t, _)| t - 0.3);
            if d > best_d {
                (best, best_d) = (a, d);
            }
        }
        player.pos = [c[0] + best.sin() * best_d, c[1] - opends::player::EYE + 0.3, c[2] + best.cos() * best_d];
        player.yaw = best + std::f32::consts::PI;
        player.pitch = -0.1;
        world.hero = None;
        eprintln!("focus on {} ({}) from {:.1} m", n.name, chars[n.chr].chr.name, best_d);
        for m in world.npcs.iter().filter(|m| (0..3).map(|k| (m.pos[k] - n.pos[k]).powi(2)).sum::<f32>() < 400.0) {
            logln!("  near: {} {:?} {:?} animated {} idle {:?} clips {}", m.name, m.pos, m.state, m.animated, m.clips.idle, chars[m.chr].chr.anims.clips.len());
        }
    }
    logln!("spawn {:?} (third person: {})", player.pos, world.hero.is_some());
    world.tick(Controls::default(), 0.0, &refs, &collider);

    let start = Instant::now();

    // `chars` is a parameter, not captured: the equipment menu swaps the hero's model.
    // `envs`: the scene's lighting in the current DrawParam bank slot; `parts_off`: map pieces
    // events have hidden.
    // A cutscene's camera: its horizontal field of view and its up (the roll).
    let cut_fov: std::cell::Cell<Option<f32>> = std::cell::Cell::new(None);
    // The game camera's field of view: its LockCamParam row's, eased ([`World::cam_fovy`]).
    let game_fov = std::cell::Cell::new(opends::game::CAM_FOVY);
    let cut_up: std::cell::Cell<Option<[f32; 3]>> = std::cell::Cell::new(None);
    // The characters' light: the environment of the collision the hero stands on
    // (`Host::hero_env`), set before each draw.
    let chr_env: std::cell::Cell<Option<usize>> = std::cell::Cell::new(None);
    // ... and the shadow light: the ShadowBank row of that collision (`Host::hero_shadow`).
    let shadow_id: std::cell::Cell<Option<u8>> = std::cell::Cell::new(None);
    // DS1's eye adaptation: the tone map's scale on the scene, set before each draw.
    // `OPENDS_OLD_LIGHT=1`: the look before DS1's lightmap formula and exposure, to compare.
    let old_light = std::env::var_os("OPENDS_OLD_LIGHT").is_some();
    let fixed_expo: Option<f32> = old_light.then_some(1.0);
    let expo: std::cell::Cell<f32> = std::cell::Cell::new(fixed_expo.unwrap_or(1.0));
    // DS1's water mirrors the scene: normal mode only, and for now only with `OPENDS_REFLECT=1`.
    // [?] Off by default until DS1's light scattering is on: without its haze the mirrored
    // Darkroot is far darker than DS1's lake (lum 12 against 38; the plain water colour gives 40). The picture (half the window's size, made again when the window
    // changes) and the height of the water it mirrors this frame.
    let reflect_on = !args.low && std::env::var_os("OPENDS_REFLECT").is_some();
    // DS1's light scattering: normal mode, with `OPENDS_SCATTER=1` for now.
    // `OPENDS_SCATTER_K`, `_RHO`, `_E` override the fit ([`opends::drawparam::ScatterFit`]).
    let scatter_fit = (!args.low && std::env::var_os("OPENDS_SCATTER").is_some()).then(|| {
        let f = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        opends::drawparam::ScatterFit { k: f("OPENDS_SCATTER_K", SCATTER_FIT.k), rho: f("OPENDS_SCATTER_RHO", SCATTER_FIT.rho), e: f("OPENDS_SCATTER_E", SCATTER_FIT.e) }
    });
    let refl_rt: std::cell::RefCell<Option<(ShadowMap, i32, i32)>> = std::cell::RefCell::new(None);
    let refl_plane: std::cell::Cell<Option<f32>> = std::cell::Cell::new(None);

    let draw = |chars: &[GpuChar], eye: [f32; 3], dir: [f32; 3], far: f32, insts: &[(usize, &[Affine], [f32; 3], opends::actor::Look)], draw_groups: [u32; 4], envs: &[opends::drawparam::Env], parts_off: &std::collections::HashSet<i64>, nb: Option<&Neighbour>, fx: &opends::fx::Effects| -> usize {
        let (w, h) = window.drawable_size();
        let aspect = w as f32 / h as f32;
        let view = match cut_up.get() {
            Some(up) => opends::math::look_dir_up(eye, dir, up),
            None => look_dir(eye, dir),
        };
        let fovy = cut_fov.get().map_or(game_fov.get(), |h| 2.0 * ((h * 0.5).tan() / aspect).atan());
        let mvp = mul(&projection(fovy, aspect, 0.1, far), &view);
        let fr = Frustum::from_mvp(&mvp);
        let time = start.elapsed().as_secs_f32();
        let env0 = &envs[scene.spawn_env];
        // The map's lights and those of the lit bonfires.
        let mut lights = scene.point_lights.clone();
        lights.extend(opends::fx::bonfire_lights(&fx.lit));
        let pl = pick_point_lights(&lights, eye);
        // DS1's shadow light this frame: the ShadowBank row of the collision underfoot.
        let shadow_lv = shadow_fb.and_then(|_| {
            let s = *shadow_id.get().and_then(|i| scene.shadows.get(i as usize)).or(scene.shadows.first())?;
            let l = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1e-6);
            Some((s, opends::shadow::light_view(&s, eye, dir.map(|v| v / l), fovy, aspect)))
        });
        let mut drawn = 0;
        unsafe {
            gl::Viewport(0, 0, w as i32, h as i32);
            let fc = env0.fog.color;
            gl::ClearColor(fc[0], fc[1], fc[2], 1.0);
            gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
            gl::UseProgram(prog.id);
            gl::Uniform1i(prog.u("u_tex"), 0);
            gl::Uniform1i(prog.u("u_lm"), 1);
            gl::Uniform1i(prog.u("u_nm"), 2);
            gl::Uniform1i(prog.u("u_sm"), 3);
            gl::Uniform1i(prog.u("u_tex2"), 4);
            gl::Uniform1f(prog.u("u_lmScale"), args.lm_scale);
            gl::Uniform1f(prog.u("u_exposure"), expo.get());
            gl::Uniform1f(prog.u("u_oldLight"), old_light as i32 as f32);
            gl::Uniform3f(prog.u("u_tint"), 1.0, 1.0, 1.0);
            gl::Uniform3f(prog.u("u_eye"), eye[0], eye[1], eye[2]);
            set_point_lights(&prog, &pl);
            // Wrapped: the mist's speeds (0.9, 1.3, 0.5) make whole cycles over 20 pi, and a small
            // value keeps its precision at fp16 (mediump on the R36S).
            gl::Uniform1f(prog.u("u_time"), time % (20.0 * std::f32::consts::PI));
            for i in 0..5 {
                gl::EnableVertexAttribArray(i);
            }
            // `set`: this map's batches (None) or the neighbour's, each with its own materials,
            // textures and lighting.
            let screen_inv = [1.0 / w.max(1) as f32, 1.0 / h.max(1) as f32];
            let mut cur_scatter = (false, u16::MAX);
            let mut cur_env = (false, usize::MAX);
            let mut cur_fog = true;
            let mut bind = |set: Option<&Neighbour>, bi: usize, lod: usize, fog: bool| {
                let (bs, ms, tx, es) = match set {
                    Some(n) => (&n.batches[..], &n.materials[..], &n.gl_tex[..], &n.envs[..]),
                    None => (&batches[..], &scene.materials[..], &gl_tex[..], envs),
                };
                let b = &bs[bi];
                let m = &ms[b.material];
                // The part's LightScatteringBank row (not on the sky: its `_LS` dome has its own).
                let row = if b.sky || scatter_fit.is_none() { u16::MAX - 1 } else { b.scatter as u16 };
                if (set.is_some(), row) != cur_scatter {
                    let rows = set.map_or(&scene.scatters[..], |n| &n.scatters[..]);
                    let s = scatter_fit.and_then(|fit| Some(rows.get(row as usize).or(rows.first())?.consts(&fit))).filter(|c| c.blend > 0.0);
                    gl::Uniform1f(prog.u("u_scOn"), s.is_some() as i32 as f32);
                    if let Some(c) = s {
                        let v = |n: &str, x: [f32; 3]| gl::Uniform3f(prog.u(n), x[0], x[1], x[2]);
                        v("u_scBeta", c.beta);
                        v("u_scRay", c.ray);
                        v("u_scMie", c.mie);
                        v("u_scHG", c.hg);
                        v("u_scLight", c.light);
                        v("u_scRefl", c.refl);
                        v("u_scSun", c.to_sun);
                        gl::Uniform1f(prog.u("u_scBlend"), c.blend);
                    }
                    cur_scatter = (set.is_some(), row);
                }
                if (set.is_some(), b.env) != cur_env || fog != cur_fog {
                    set_env(&prog, &es[b.env.min(es.len() - 1)], fog);
                    cur_env = (set.is_some(), b.env);
                    cur_fog = fog;
                }
                let t = |o: Option<usize>, f: u32| o.map_or(f, |i| tx[i]);
                gl::ActiveTexture(gl::TEXTURE1);
                gl::BindTexture(gl::TEXTURE_2D, t(m.lightmap, fb_black));
                gl::ActiveTexture(gl::TEXTURE2);
                gl::BindTexture(gl::TEXTURE_2D, t(m.normal, fb_normal));
                gl::ActiveTexture(gl::TEXTURE3);
                gl::BindTexture(gl::TEXTURE_2D, t(m.specular, fb_black));
                gl::ActiveTexture(gl::TEXTURE4);
                gl::BindTexture(gl::TEXTURE_2D, t(m.diffuse2, fb_diffuse));
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindTexture(gl::TEXTURE_2D, t(m.diffuse, fb_diffuse));
                gl::Uniform1f(prog.u("u_useD2"), m.diffuse2.is_some() as i32 as f32);
                let (k, c) = (m.info.diffuse_power, m.info.diffuse_color);
                gl::Uniform3f(prog.u("u_tint"), k * c[0], k * c[1], k * c[2]);
                gl::Uniform1f(prog.u("u_useLm"), m.lightmap.is_some() as i32 as f32);
                gl::Uniform1f(prog.u("u_shOn"), (shadow_lv.is_some() && b.receives) as i32 as f32);
                gl::Uniform1f(prog.u("u_useNm"), m.normal.is_some() as i32 as f32);
                gl::Uniform1f(prog.u("u_useSm"), m.specular.is_some() as i32 as f32);
                gl::Uniform1f(prog.u("u_lit"), m.info.lit as i32 as f32);
                gl::Uniform1f(prog.u("u_fogWall"), m.info.fog_wall as i32 as f32);
                gl::Uniform2f(prog.u("u_scroll"), (m.info.scroll[0] * time).fract(), (m.info.scroll[1] * time).fract());
                let (lo, hi) = m.info.normal_to_alpha.unwrap_or((0.0, 0.0));
                gl::Uniform2f(prog.u("u_n2a"), lo, hi);
                // Objects without a lightmap: DS1's HemEnv. [?] Its map pieces without one would be
                // HemEnv too, but that darkens Firelink's calibrated cliffs until the exposure
                // and the env strength's scale are in.
                gl::Uniform1f(prog.u("u_hemEnv"), if b.object && m.lightmap.is_none() && m.info.hem_env { hem_env() } else { 0.0 });
                let fades = m.info.vertex_color && matches!(m.info.blend, Blend::Alpha | Blend::Add) && m.diffuse2.is_none();
                gl::Uniform2f(prog.u("u_vcol"), m.info.vertex_color as i32 as f32, fades as i32 as f32);
                // Water: its own shader, with the vertex colour and alpha (its shores fade).
                match m.info.water {
                    Some(w) => {
                        gl::Uniform1f(prog.u("u_water"), 1.0);
                        gl::Uniform2f(prog.u("u_vcol"), 1.0, 1.0);
                        gl::Uniform4f(prog.u("u_wCol"), w.color[0], w.color[1], w.color[2], w.color[3]);
                        gl::Uniform3f(prog.u("u_wFres"), w.fresnel[0], w.fresnel[1], w.fresnel[2]);
                        gl::Uniform3f(prog.u("u_wFresCol"), w.fresnel_color[0], w.fresnel_color[1], w.fresnel_color[2]);
                        gl::Uniform3f(prog.u("u_wMisc"), w.wave_height, w.specular_power, w.fade_begin);
                        gl::Uniform3f(prog.u("u_wTile"), w.tile_scale[0], w.tile_scale[1], w.tile_scale[2]);
                        gl::Uniform3f(prog.u("u_wBlend"), w.tile_blend[0], w.tile_blend[1], w.tile_blend[2]);
                        let o = |k: usize, c: usize| (w.scroll[k][c] * time).fract();
                        gl::Uniform4f(prog.u("u_wOff01"), o(0, 0), o(0, 1), o(1, 0), o(1, 1));
                        gl::Uniform2f(prog.u("u_wOff2"), o(2, 0), o(2, 1));
                        // The mirrored scene where it was drawn for this water's plane.
                        let mirrored = refl_plane.get().is_some_and(|y| ((b.lo[1] + b.hi[1]) * 0.5 - y).abs() < 0.3);
                        gl::Uniform1f(prog.u("u_reflOn"), mirrored as i32 as f32);
                        gl::Uniform3f(prog.u("u_reflInfo"), screen_inv[0], screen_inv[1], w.reflect_band);
                    }
                    None => gl::Uniform1f(prog.u("u_water"), 0.0),
                }
                gl::Uniform1f(prog.u("u_alphaRef"), if m.info.blend == Blend::AlphaTest { 0.5 } else { -1.0 });
                gl::Uniform1f(prog.u("u_alpha"), if m.info.blend == Blend::Water { 0.75 } else { 1.0 });
                if args.cull && !m.two_sided && !b.sky {
                    gl::Enable(gl::CULL_FACE);
                } else {
                    gl::Disable(gl::CULL_FACE);
                }
                gl::BindBuffer(gl::ARRAY_BUFFER, b.vbo);
                gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, b.ibo);
                let s = VERT_BYTES as i32;
                gl::VertexAttribPointer(0, 3, gl::FLOAT, gl::FALSE, s, std::ptr::null());
                gl::VertexAttribPointer(1, 2, gl::FLOAT, gl::FALSE, s, 12 as *const _);
                gl::VertexAttribPointer(2, 2, gl::FLOAT, gl::FALSE, s, 20 as *const _);
                gl::VertexAttribPointer(3, 4, gl::BYTE, gl::TRUE, s, 28 as *const _);
                gl::VertexAttribPointer(4, 4, gl::BYTE, gl::TRUE, s, 32 as *const _);
                // Diffuse_2's UVs only around this draw: no other program reads attribute 5.
                gl::EnableVertexAttribArray(5);
                gl::VertexAttribPointer(5, 2, gl::FLOAT, gl::FALSE, s, 36 as *const _);
                // The vertex colour likewise (the effects pass leaves it off: u_vcol 0).
                gl::EnableVertexAttribArray(6);
                gl::VertexAttribPointer(6, 4, gl::UNSIGNED_BYTE, gl::TRUE, s, 44 as *const _);
                let (first, count) = b.lods[lod];
                gl::DrawElements(gl::TRIANGLES, count as i32, gl::UNSIGNED_SHORT, (first as usize * 2) as *const _);
                gl::DisableVertexAttribArray(5);
                gl::DisableVertexAttribArray(6);
            };
            // FLVER winding is clockwise; the mirrored projection flips it to counter-clockwise.
            gl::FrontFace(gl::CCW);
            gl::CullFace(gl::BACK);

            // Sky: centred on the eye, behind everything, unfogged.
            if !sky.is_empty() {
                let mvp_sky = mul(&projection(1.15, aspect, 1.0, 50000.0), &view);
                gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, mvp_sky.as_ptr());
                gl::Uniform3f(prog.u("u_offset"), eye[0] - sky_center[0], eye[1] - sky_center[1], eye[2] - sky_center[2]);
                gl::Disable(gl::DEPTH_TEST);
                gl::DepthMask(gl::FALSE);
                gl::Enable(gl::BLEND);
                gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
                // [?] The sky unexposed: its MTD's x7 already matches DS1's frames as is (part
                // 1 at 13:00), where Firelink's exposure of ~2 would turn it white.
                gl::Uniform1f(prog.u("u_exposure"), 1.0);
                for &i in &sky {
                    // Day and night skies are map parts events switch (Anor Londo).
                    if batches[i].part != 0 && parts_off.contains(&batches[i].part) {
                        continue;
                    }
                    let m = &scene.materials[batches[i].material];
                    if m.info.blend == Blend::Add {
                        gl::BlendFunc(gl::SRC_ALPHA, gl::ONE);
                    } else {
                        gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
                    }
                    bind(None, i, 0, false);
                    drawn += 1;
                }
            }
            gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, mvp.as_ptr());
            gl::Uniform3f(prog.u("u_offset"), 0.0, 0.0, 0.0);
            gl::Uniform1f(prog.u("u_exposure"), expo.get());
            gl::Enable(gl::DEPTH_TEST);
            gl::DepthMask(gl::TRUE);
            gl::Disable(gl::BLEND);

            // DS1's shadows: the casters' depth into the shadow map (the objects flagged to
            // cast and the characters; map pieces' shadows are in their lightmaps), then the
            // receivers read it ([`opends::shadow`]).
            if let (Some((s, lv)), Some(sm)) = (shadow_lv, shadow_fb) {
                let lfr = Frustum::from_mvp(&lv.mvp);
                let n = opends::shadow::MAP_SIZE as i32;
                gl::ActiveTexture(gl::TEXTURE5);
                gl::BindTexture(gl::TEXTURE_2D, 0);
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindFramebuffer(gl::FRAMEBUFFER, sm.fbo);
                gl::Viewport(0, 0, n, n);
                gl::ClearColor(1.0, 1.0, 1.0, 1.0);
                gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
                gl::Uniform1f(prog.u("u_depthOut"), 1.0);
                gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, lv.mvp.as_ptr());
                for &i in &opaque {
                    let b = &batches[i];
                    if b.casts && (0..4).any(|k| draw_groups[k] & b.draw[k] != 0) && !(b.part != 0 && parts_off.contains(&b.part)) && lfr.intersects_aabb(b.lo, b.hi) {
                        bind(None, i, 0, false);
                    }
                }
                gl::Uniform1f(prog.u("u_depthOut"), 0.0);
                // Fading bodies and phantoms cast none.
                let casters: Vec<_> = insts.iter().filter(|c| c.3.alpha >= 0.99).cloned().collect();
                if !casters.is_empty() {
                    gl::UseProgram(sprog.id);
                    gl::Uniform1f(sprog.u("u_depthOut"), 1.0);
                    draw_chars(&sprog, chars, &casters, &lv.mvp, &lfr, eye, far, env0, args.lm_scale, args.cull, fb_black, &pl);
                    gl::Uniform1f(sprog.u("u_depthOut"), 0.0);
                    gl::UseProgram(prog.id);
                }

                gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
                gl::Viewport(0, 0, w as i32, h as i32);
                gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, mvp.as_ptr());
                gl::ActiveTexture(gl::TEXTURE5);
                gl::BindTexture(gl::TEXTURE_2D, sm.tex);
                gl::ActiveTexture(gl::TEXTURE0);
                gl::Uniform1i(prog.u("u_shTex"), 5);
                gl::UniformMatrix4fv(prog.u("u_shMat"), 1, gl::FALSE, lv.tex.as_ptr());
                gl::Uniform3f(prog.u("u_shK"), s.k[0], s.k[1], s.k[2]);
                gl::Uniform3f(prog.u("u_shFade"), lv.fade_end, 1.0 / lv.fade_len, lv.bias);
            }

            // `groups`: the draw groups to test (a neighbour's pieces use their own map's bits);
            // `seen`: the view's frustum (the mirrored view's for the water's picture).
            let visible_by = |b: &GpuBatch, groups: [u32; 4], seen: &Frustum| -> Option<(usize, f32)> {
                // DS1's draw groups: only the pieces seen from the collision the hero stands on
                // (far-only backdrops and stand-ins stay hidden up close).
                if !(0..4).any(|k| groups[k] & b.draw[k] != 0) || (b.part != 0 && parts_off.contains(&b.part)) || !seen.intersects_aabb(b.lo, b.hi) {
                    return None;
                }
                let c = [(b.lo[0] + b.hi[0]) / 2.0, (b.lo[1] + b.hi[1]) / 2.0, (b.lo[2] + b.hi[2]) / 2.0];
                let r = ((b.hi[0] - b.lo[0]).powi(2) + (b.hi[2] - b.lo[2]).powi(2)).sqrt() / 2.0;
                let d = ((c[0] - eye[0]).powi(2) + (c[1] - eye[1]).powi(2) + (c[2] - eye[2]).powi(2)).sqrt();
                if d - r > far {
                    return None;
                }
                let near = (d - r).max(0.0);
                let lod = if near < args.lod[0] { 0 } else if near < args.lod[1] { 1 } else { 2 };
                Some((lod, d))
            };
            let visible_in = |b: &GpuBatch, groups: [u32; 4]| visible_by(b, groups, &fr);
            let visible = |b: &GpuBatch| visible_in(b, draw_groups);
            let nb_groups = nb.map_or(draw_groups, |n| n.groups);

            // DS1's water mirrors the scene (FRPG_Water_Reflect's s0): the sky, the map and the
            // characters drawn mirrored in the plane of the nearest water in view, at half size,
            // what is under the plane dropped; the water reads it where it lies on screen.
            refl_plane.set(None);
            let plane = if reflect_on {
                blended
                    .iter()
                    .chain(opaque.iter())
                    .filter_map(|&i| {
                        let b = &batches[i];
                        scene.materials[b.material].info.water?;
                        let (_, d) = visible(b).filter(|_| b.hi[1] - b.lo[1] < 0.5)?;
                        Some((d, (b.lo[1] + b.hi[1]) * 0.5))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|p| p.1)
                    .filter(|&y| eye[1] > y + 0.05)
            } else {
                None
            };
            if let Some(y) = plane {
                let (rw, rh) = ((w as i32 / 2).max(1), (h as i32 / 2).max(1));
                let mut rt = refl_rt.borrow_mut();
                if rt.as_ref().is_none_or(|t| (t.1, t.2) != (rw, rh)) {
                    if let Some(t) = rt.take() {
                        t.0.delete();
                    }
                    *rt = render_target(rw, rh, true).map(|t| (t, rw, rh));
                }
                if let Some((t, ..)) = rt.as_ref() {
                    // y -> 2 x plane - y (column-major), and the eye mirrored with it.
                    let mirror = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0 * y, 0.0, 1.0];
                    let mvp_r = mul(&mvp, &mirror);
                    let fr_r = Frustum::from_mvp(&mvp_r);
                    let eye_r = [eye[0], 2.0 * y - eye[1], eye[2]];
                    gl::ActiveTexture(gl::TEXTURE6);
                    gl::BindTexture(gl::TEXTURE_2D, 0);
                    gl::ActiveTexture(gl::TEXTURE0);
                    gl::BindFramebuffer(gl::FRAMEBUFFER, t.fbo);
                    gl::Viewport(0, 0, rw, rh);
                    gl::ClearColor(fc[0], fc[1], fc[2], 1.0);
                    gl::Clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
                    // Mirrored, the winding turns.
                    gl::FrontFace(gl::CW);
                    gl::Uniform3f(prog.u("u_eye"), eye_r[0], eye_r[1], eye_r[2]);
                    if !sky.is_empty() {
                        let mvp_sky = mul(&mul(&projection(1.15, aspect, 1.0, 50000.0), &view), &mirror);
                        gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, mvp_sky.as_ptr());
                        gl::Uniform3f(prog.u("u_offset"), eye_r[0] - sky_center[0], eye_r[1] - sky_center[1], eye_r[2] - sky_center[2]);
                        gl::Disable(gl::DEPTH_TEST);
                        gl::DepthMask(gl::FALSE);
                        gl::Enable(gl::BLEND);
                        gl::Uniform1f(prog.u("u_exposure"), 1.0);
                        for &i in &sky {
                            if batches[i].part != 0 && parts_off.contains(&batches[i].part) {
                                continue;
                            }
                            match scene.materials[batches[i].material].info.blend {
                                Blend::Add => gl::BlendFunc(gl::SRC_ALPHA, gl::ONE),
                                _ => gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA),
                            }
                            bind(None, i, 0, false);
                        }
                        gl::Uniform3f(prog.u("u_offset"), 0.0, 0.0, 0.0);
                        gl::Uniform1f(prog.u("u_exposure"), expo.get());
                        gl::Enable(gl::DEPTH_TEST);
                        gl::DepthMask(gl::TRUE);
                        gl::Disable(gl::BLEND);
                    }
                    gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, mvp_r.as_ptr());
                    gl::Uniform2f(prog.u("u_clip"), 1.0, y);
                    for &i in &opaque {
                        if let Some((lod, _)) = visible_by(&batches[i], draw_groups, &fr_r) {
                            bind(None, i, lod, true);
                            drawn += 1;
                        }
                    }
                    if let Some(n) = nb {
                        for &i in &n.opaque {
                            if let Some((lod, _)) = visible_by(&n.batches[i], nb_groups, &fr_r) {
                                bind(nb, i, lod, true);
                                drawn += 1;
                            }
                        }
                    }
                    gl::Uniform2f(prog.u("u_clip"), 0.0, 0.0);
                    if !insts.is_empty() {
                        let lit = opends::drawparam::character_light(chr_env.get().and_then(|i| envs.get(i)).unwrap_or(env0));
                        gl::UseProgram(sprog.id);
                        gl::Uniform1f(sprog.u("u_exposure"), expo.get());
                        drawn += draw_chars(&sprog, chars, insts, &mvp_r, &fr_r, eye_r, far, &lit, args.lm_scale, args.cull, fb_black, &pl);
                        gl::UseProgram(prog.id);
                    }
                    gl::Uniform3f(prog.u("u_eye"), eye[0], eye[1], eye[2]);
                    gl::FrontFace(gl::CCW);
                    gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
                    gl::Viewport(0, 0, w as i32, h as i32);
                    gl::UniformMatrix4fv(prog.u("u_mvp"), 1, gl::FALSE, mvp.as_ptr());
                    gl::ActiveTexture(gl::TEXTURE6);
                    gl::BindTexture(gl::TEXTURE_2D, t.tex);
                    gl::ActiveTexture(gl::TEXTURE0);
                    gl::Uniform1i(prog.u("u_reflTex"), 6);
                    refl_plane.set(Some(y));
                }
            }
            for &i in &opaque {
                if let Some((lod, _)) = visible(&batches[i]) {
                    bind(None, i, lod, true);
                    drawn += 1;
                }
            }
            if let Some(n) = nb {
                for &i in &n.opaque {
                    if let Some((lod, _)) = visible_in(&n.batches[i], nb_groups) {
                        bind(nb, i, lod, true);
                        drawn += 1;
                    }
                }
            }
            if !insts.is_empty() {
                let lit = opends::drawparam::character_light(chr_env.get().and_then(|i| envs.get(i)).unwrap_or(env0));
                gl::UseProgram(sprog.id);
                gl::Uniform1f(sprog.u("u_exposure"), expo.get());
                drawn += draw_chars(&sprog, chars, insts, &mvp, &fr, eye, far, &lit, args.lm_scale, args.cull, fb_black, &pl);
                gl::UseProgram(prog.id);
            }
            // Blended: back to front, no depth writes.
            let mut list: Vec<(Option<&Neighbour>, usize, usize, f32)> =
                blended.iter().filter_map(|&i| visible(&batches[i]).map(|(l, d)| (None, i, l, d))).collect();
            if let Some(n) = nb {
                list.extend(n.blended.iter().filter_map(|&i| visible_in(&n.batches[i], nb_groups).map(|(l, d)| (nb, i, l, d))));
            }
            list.sort_by(|a, b| b.3.total_cmp(&a.3));
            gl::Enable(gl::BLEND);
            gl::DepthMask(gl::FALSE);
            for (set, i, lod, _) in list {
                let blend = match set {
                    Some(n) => n.materials[n.batches[i].material].info.blend,
                    None => scene.materials[batches[i].material].info.blend,
                };
                match blend {
                    Blend::Add => gl::BlendFunc(gl::SRC_ALPHA, gl::ONE),
                    Blend::Mul => gl::BlendFunc(gl::DST_COLOR, gl::ZERO),
                    _ => gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA),
                }
                bind(set, i, lod, true);
                drawn += 1;
            }
            // Effect stand-ins, additive, unlit and unfogged: summon signs (a slowly pulsing
            // golden glow on the ground), bonfire fires and pickup glows.
            let mut flames = if fire_tex.is_empty() { Vec::new() } else { opends::fx::bonfire_flames(&fx.fires, eye, time) };
            if !fire_tex.is_empty() {
                flames.extend(opends::fx::pickup_glows(&fx.glows, eye, time));
                flames.extend(opends::fx::floor_message_glows(&fx.messages, eye, time));
                flames.extend(opends::fx::bullet_glows(&fx.orbs, eye, time));
            }
            let arrows = opends::fx::arrow_quads(&fx.arrows, eye);
            if !fx.signs.is_empty() || !flames.is_empty() || !arrows.is_empty() {
                set_env(&prog, env0, false);
                gl::BlendFunc(gl::SRC_ALPHA, gl::ONE);
                gl::Disable(gl::CULL_FACE);
                gl::ActiveTexture(gl::TEXTURE0);
                for (u, v) in [("u_useLm", 0.0), ("u_useNm", 0.0), ("u_useSm", 0.0), ("u_useD2", 0.0), ("u_lit", 0.0), ("u_fogWall", 0.0), ("u_alphaRef", -1.0), ("u_alpha", 1.0), ("u_ash", 0.0), ("u_water", 0.0), ("u_scOn", 0.0)] {
                    gl::Uniform1f(prog.u(u), v);
                }
                gl::Uniform2f(prog.u("u_scroll"), 0.0, 0.0);
                gl::Uniform2f(prog.u("u_n2a"), 0.0, 0.0);
                gl::Uniform2f(prog.u("u_vcol"), 0.0, 0.0);
                let attribs = || {
                    let s = VERT_BYTES as i32;
                    gl::VertexAttribPointer(0, 3, gl::FLOAT, gl::FALSE, s, std::ptr::null());
                    gl::VertexAttribPointer(1, 2, gl::FLOAT, gl::FALSE, s, 12 as *const _);
                    gl::VertexAttribPointer(2, 2, gl::FLOAT, gl::FALSE, s, 20 as *const _);
                    gl::VertexAttribPointer(3, 4, gl::BYTE, gl::TRUE, s, 28 as *const _);
                    gl::VertexAttribPointer(4, 4, gl::BYTE, gl::TRUE, s, 32 as *const _);
                };
                if !fx.signs.is_empty() {
                    gl::BindTexture(gl::TEXTURE_2D, sign_tex);
                    gl::BindBuffer(gl::ARRAY_BUFFER, sign_quad.vbo);
                    gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, sign_quad.ibo);
                    attribs();
                    let pulse = 0.8 + 0.2 * (time * 2.0).sin();
                    gl::Uniform3f(prog.u("u_tint"), SIGN_GOLD[0] * pulse, SIGN_GOLD[1] * pulse, SIGN_GOLD[2] * pulse);
                    for p in &fx.signs {
                        gl::Uniform3f(prog.u("u_offset"), p[0], p[1] + 0.04, p[2]);
                        gl::DrawElements(gl::TRIANGLES, 6, gl::UNSIGNED_SHORT, std::ptr::null());
                        drawn += 1;
                    }
                    gl::Uniform3f(prog.u("u_offset"), 0.0, 0.0, 0.0);
                }
                if !flames.is_empty() {
                    let n = flames.len().min(MAX_FLAMES);
                    let verts: Vec<opends::map::Vertex> = flames[..n]
                        .iter()
                        .flat_map(|f| {
                            let [u0, v0, u1, v1] = f.uv;
                            let uv = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
                            (0..4).map(move |i| opends::map::Vertex { pos: f.corners[i], uv0: uv[i], uv1: uv[i], nrm: [0, 127, 0, 0], tan: [127, 0, 0, 127], uv2: uv[i], col: [255; 4] })
                        })
                        .collect();
                    gl::BindBuffer(gl::ARRAY_BUFFER, flame_buf.vbo);
                    gl::BufferSubData(gl::ARRAY_BUFFER, 0, (verts.len() * VERT_BYTES) as isize, verts.as_ptr() as *const _);
                    gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, flame_buf.ibo);
                    attribs();
                    for (q, f) in flames[..n].iter().enumerate() {
                        gl::BindTexture(gl::TEXTURE_2D, fire_tex[f.tex]);
                        gl::Uniform3f(prog.u("u_tint"), f.tint[0], f.tint[1], f.tint[2]);
                        gl::DrawElements(gl::TRIANGLES, 6, gl::UNSIGNED_SHORT, (q * 12) as *const _);
                        drawn += 1;
                    }
                }
                // Arrows in flight: dark shafts, blended over (not added to) the scene.
                if !arrows.is_empty() {
                    gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
                    let n = arrows.len().min(MAX_FLAMES);
                    let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
                    let verts: Vec<opends::map::Vertex> = arrows[..n].iter().flat_map(|q| (0..4).map(move |i| opends::map::Vertex { pos: q[i], uv0: uv[i], uv1: uv[i], nrm: [0, 127, 0, 0], tan: [127, 0, 0, 127], uv2: uv[i], col: [255; 4] })).collect();
                    gl::BindBuffer(gl::ARRAY_BUFFER, flame_buf.vbo);
                    gl::BufferSubData(gl::ARRAY_BUFFER, 0, (verts.len() * VERT_BYTES) as isize, verts.as_ptr() as *const _);
                    gl::BindBuffer(gl::ELEMENT_ARRAY_BUFFER, flame_buf.ibo);
                    attribs();
                    gl::BindTexture(gl::TEXTURE_2D, white);
                    let c = opends::fx::ARROW_COLOUR;
                    gl::Uniform3f(prog.u("u_tint"), c[0], c[1], c[2]);
                    gl::DrawElements(gl::TRIANGLES, (6 * n) as i32, gl::UNSIGNED_SHORT, std::ptr::null());
                    drawn += 1;
                }
                gl::Uniform3f(prog.u("u_tint"), 1.0, 1.0, 1.0);
            }
            gl::DepthMask(gl::TRUE);
            gl::Disable(gl::BLEND);
        }
        drawn
    };

    mark("event geometry + char upload");
    eprintln!("phase total: {:.2}s", t0.elapsed().as_secs_f32());
    let mut deaths = world.deaths;
    if let Some(path) = &args.screenshot {
        let (eye, dir) = if world.hero.is_some() {
            let s = carry.shot_input.clone().unwrap_or_else(|| args.shot_input.clone());
            let s = s.as_str();
            // `flag=11810000`: set an event flag (here: the Asylum left behind), before the
            // constructors run so they see it as a save would have it.
            for id in s.split(',').filter_map(|w| w.trim().strip_prefix("flag=")?.parse::<i64>().ok()) {
                talk.flags.insert(id, true);
                eprintln!("flag {id} on");
            }
            // Let the constructors run (registers bonfires, applies enable states).
            step_events(&mut vm, &mut host, &mut world, &mut talk.flags, false, 0.0, &mut deaths, &collider);
            sync_events(&mut host, &ev_geo, &mut collider, &batches);
            // The tokens place the hero themselves: drop a same-map start warp queued by the
            // constructors (the Asylum intro cutscene puts a new hero at the cell start point).
            host.warp = host.warp.take().filter(|(m, _)| *m != map);
            // `give=2010`: put a goods item (e.g. a key) in the inventory.
            for id in s.split(',').filter_map(|w| w.trim().strip_prefix("give=")?.parse::<i64>().ok()) {
                world.obtain(opends::inventory::Item { kind: opends::inventory::ItemKind::Goods, id, num: 1 });
                eprintln!("give: goods {id}");
            }
            // `giveall`: every item in the inventory (as `--giveall`).
            if s.split(',').any(|w| w.trim() == "giveall") {
                give_all(&mut world, false);
            }
            // `maxlevel`: every attribute at 99 (as F6).
            if s.split(',').any(|w| w.trim() == "maxlevel") {
                max_level(&mut world);
            }
            // `stain`: a bloodstain of 1000 souls 2 m in front of the hero (to see its glow).
            if s.split(',').any(|w| w.trim() == "stain") {
                if let Some((_, h)) = &world.hero {
                    let (p, f) = (h.body.pos, h.facing);
                    world.progress.bloodstain = Some(opends::progress::Bloodstain { pos: [p[0] + 2.0 * f.sin(), p[1], p[2] + 2.0 * f.cos()], souls: 1000, humanity: 0 });
                }
            }
            // `wear=<slot>:<id>`: own and equip an item (slots: 0 R weapon, 1 L weapon, 2 head,
            // 3 chest, 4 hands, 5 legs; -1 takes the slot's piece off).
            for (slot, id) in s.split(',').filter_map(|w| w.trim().strip_prefix("wear=")?.split_once(':')).filter_map(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<i64>().ok()?))) {
                if id >= 0 && slot < opends::equip::SLOTS {
                    world.inventory.add(opends::inventory::Item { kind: opends::equip::slot_kind(slot), id, num: 1 });
                }
                eprintln!("wear: slot {slot} item {id}: {}", world.equip(slot, id));
            }
            // `quick=<id>`: 10 of goods `id` in the first usable-item slot, chosen (`estus` then
            // presses the item button: `quick=292,estus` throws a Firebomb).
            for id in s.split(',').filter_map(|w| w.trim().strip_prefix("quick=")?.parse::<i64>().ok()) {
                world.inventory.add(opends::inventory::Item { kind: opends::inventory::ItemKind::Goods, id, num: 10 });
                world.equipment.items[0] = id;
                world.equipment.quick = id;
                eprintln!("quick: goods {id}");
            }
            // `ammo=<k>:<id>`: 30 of arrow or bolt `id` in ammo slot k (0, 1 arrows; 2, 3 bolts).
            for (k, id) in s.split(',').filter_map(|w| w.trim().strip_prefix("ammo=")?.split_once(':')).filter_map(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<i64>().ok()?))) {
                if k < opends::equip::AMMO_SLOTS {
                    world.inventory.add(opends::inventory::Item { kind: opends::inventory::ItemKind::Weapon, id, num: 30 });
                    world.equipment.ammo[k] = id;
                    eprintln!("ammo: slot {k} item {id}");
                }
            }
            // `cycle=r` / `cycle=l` / `cycle=item`: press D-pad right / left / down once at the
            // start (the weapon swap skips the free-hero check: the hero may still be landing).
            for w in s.split(',').filter_map(|w| w.trim().strip_prefix("cycle=")) {
                match w {
                    "r" | "l" => {
                        if world.equipment.swap(if w == "r" { opends::equip::RIGHT } else { opends::equip::LEFT }) {
                            world.equip_changed = true;
                            world.apply_equipment();
                        }
                    }
                    "item" => world.cycle_quick(),
                    _ => {}
                }
                eprintln!("cycle {w}: {:?} quick {}", world.equipment.ids, world.quick_item());
            }
            if std::mem::take(&mut world.equip_changed) {
                reequip_hero(vfs, args, &mut world, &mut chars, &[fb_diffuse, fb_normal, fb_black, white], white, fb_diffuse);
                refs = chars.iter().map(|g| &g.chr).collect();
            }
            if s.contains("door") || s.contains("bonfire") {
                // Stand in front of the nearest ObjAct object / bonfire, facing it.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |p: [f32; 3]| (0..3).map(|k| (p[k] - hp[k]).powi(2)).sum::<f32>();
                let objs: Vec<usize> = if s.contains("door") { host.objacts.iter().map(|a| a.object).collect() } else { host.bonfires.iter().map(|b| b.object).collect() };
                let mut order: Vec<(usize, [f32; 3], [f32; 3])> = objs.iter().map(|&o| (o, scene.object_parts[o].lo, scene.object_parts[o].hi)).collect();
                order.sort_by(|a, b| d2(a.1).total_cmp(&d2(b.1)));
                let target = order.into_iter().find_map(|(o, lo, hi)| {
                    let c = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
                    // Doors: step out along the thin axis; bonfires: 1.3 m towards the hero.
                    let cands: Vec<([f32; 2], f32)> = if s.contains("door") {
                        if hi[0] - lo[0] >= hi[2] - lo[2] {
                            vec![([c[0], hi[2] + 0.8], 0.0), ([c[0], lo[2] - 0.8], 0.0)]
                        } else {
                            vec![([hi[0] + 0.8, c[2]], 0.0), ([lo[0] - 0.8, c[2]], 0.0)]
                        }
                    } else {
                        (0..8).map(|k| k as f32 * std::f32::consts::FRAC_PI_4).map(|a| ([c[0] + a.sin() * 1.3, c[2] + a.cos() * 1.3], 0.0)).collect()
                    };
                    cands.into_iter().find_map(|(at, _)| {
                        let g = collider.ground(at[0], at[1], c[1] + 1.5, 3.0).filter(|g| (g - c[1]).abs() < 0.6)?;
                        Some((o, [at[0], g, at[1]], (c[0] - at[0]).atan2(c[2] - at[1])))
                    })
                });
                if let (Some((o, at, facing)), Some((_, h))) = (target, &mut world.hero) {
                    h.body = Player::new([at[0], at[1] + 0.1, at[2]]);
                    h.facing = facing;
                    world.cam_yaw = facing;
                    world.cam_pitch = -0.25;
                    eprintln!("{s}: facing object {} ({}) from {at:?}", scene.object_parts[o].name, scene.object_parts[o].model);
                }
            }
            if s.contains("turn") {
                if let Some((_, h)) = &mut world.hero {
                    h.facing += std::f32::consts::PI;
                }
            }
            let mv = if s.contains("climbdown") {
                [0.0, -1.0]
            } else if s.contains("run") || s.contains("roll") || s.contains("jump") || s.contains("climb") {
                [0.0, 1.0]
            } else {
                [0.0, 0.0]
            };
            if s.contains("climb") {
                // Stand at the bottom of the nearest ladder, facing it, and climb.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |l: &opends::player::Ladder| (0..3).map(|k| (l.base[k] - hp[k]).powi(2)).sum::<f32>();
                if let (Some(l), Some((_, h))) = (scene.ladders.iter().min_by(|a, b| d2(a).total_cmp(&d2(b))), &mut world.hero) {
                    h.body = Player::new([l.base[0], l.base[1] + 0.1, l.base[2]]);
                    h.facing = l.yaw;
                    world.cam_yaw = l.yaw;
                    world.cam_pitch = -0.1;
                    eprintln!("climb: ladder base {:?} top {:?}", l.base, l.top);
                    if s.contains("climbdown") {
                        // On the landing, facing the hole: the way down.
                        h.body = Player::new(l.top);
                        h.facing = l.yaw + std::f32::consts::PI;
                    }
                }
            }
            if s.contains("break") {
                // Stand 1 m from the nearest breakable object that has floor in front of it.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |b: &opends::dynamic::Breakable| (0..3).map(|k| (b.base()[k] - hp[k]).powi(2)).sum::<f32>();
                let mut order: Vec<&opends::dynamic::Breakable> = world.breakables.iter().collect();
                order.sort_by(|a, b| d2(a).total_cmp(&d2(b)));
                let target = order.into_iter().find_map(|b| {
                    let (p, d) = (b.base(), b.radius() + 0.9);
                    let away = (hp[0] - p[0]).atan2(hp[2] - p[2]);
                    let at = [p[0] + away.sin() * d, p[2] + away.cos() * d];
                    // Floor at the stance and beyond the object, so attack root motion can't carry us off a ledge.
                    let beyond = [p[0] - away.sin() * 1.5, p[2] - away.cos() * 1.5];
                    collider.ground(beyond[0], beyond[1], p[1] + 1.0, 1.6).filter(|g| (g - p[1]).abs() < 0.4)?;
                    let g = collider.ground(at[0], at[1], p[1] + 1.0, 1.6).filter(|g| (g - p[1]).abs() < 0.4)?;
                    if let Some(nav) = &navmesh {
                        let mid = [(at[0] + p[0]) / 2.0, g, (at[1] + p[2]) / 2.0];
                        (nav.on_mesh([at[0], g, at[1]]) && nav.on_mesh(mid)).then_some(())?;
                    }
                    Some(([at[0], g, at[1]], away + std::f32::consts::PI, b.name.clone(), p))
                });
                if let (Some((at, facing, name, p)), Some((_, h))) = (target, &mut world.hero) {
                    h.body = Player::new([at[0], at[1] + 0.1, at[2]]);
                    h.facing = facing;
                    world.cam_yaw = facing;
                    world.cam_pitch = -0.3;
                    eprintln!("break: facing {name} at {p:?}");
                }
            }
            if s.contains("talk") {
                // Stand 1.5 m in front of the nearest NPC that has a talk script, facing it.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |n: &Npc| (0..3).map(|k| (n.pos[k] - hp[k]).powi(2)).sum::<f32>();
                // `talk=181602`: that talk script's NPC (Oscar) instead.
                let only = s.split(',').find_map(|w| w.trim().strip_prefix("talk=")?.parse::<i64>().ok());
                let target = world.npcs.iter().filter(|n| talk.scripts.contains_key(&(n.stats.talk_id as i32)) && only.is_none_or(|t| n.stats.talk_id as i64 == t)).min_by(|a, b| d2(a).total_cmp(&d2(b))).map(|n| (n.pos, n.facing, n.name.clone(), n.stats.talk_id));
                if let (Some((p, f, name, tid)), Some((_, h))) = (target, &mut world.hero) {
                    h.body = Player::new([p[0] + f.sin() * 1.5, p[1] + 0.2, p[2] + f.cos() * 1.5]);
                    h.facing = f + std::f32::consts::PI;
                    world.cam_yaw = h.facing;
                    world.cam_pitch = -0.15;
                    eprintln!("talk: facing {name} (t{tid})");
                    if s.contains("slaytalker") {
                        // A dead NPC must not talk (its body stays).
                        if let Some(n) = world.npcs.iter_mut().find(|n| n.name == name) {
                            n.hurt(1.0e6);
                        }
                    }
                }
            }
            if s.contains("die") {
                // The hero at 0 HP: the death screen.
                if let Some((_, h)) = &mut world.hero {
                    h.hp = 0.0;
                    h.dead_time = 0.0;
                    h.action = opends::actor::Action::Death;
                }
            }
            if let Some(name) = s.split(',').find_map(|w| w.trim().strip_prefix("bossbar=")?.parse::<i64>().ok()) {
                // `bossbar=<NpcName id>`: show the nearest hostile NPC's HP as a boss bar.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |n: &Npc| (0..3).map(|k| (n.pos[k] - hp[k]).powi(2)).sum::<f32>();
                if let Some(n) = world.npcs.iter().filter(|n| n.stats.hostile && n.enabled).min_by(|a, b| d2(a).total_cmp(&d2(b))) {
                    host.ui.boss_bars.push((n.entity as i64, name));
                }
            }
            if s.contains("human") {
                // Human form with some humanity (the HUD's bright digits).
                world.progress.human = true;
                world.progress.humanity = 12;
            }
            if s.contains("weak") {
                // Test the kill paths (boss defeat events): hostile NPCs at 1 HP.
                for n in world.npcs.iter_mut().filter(|n| n.stats.hostile) {
                    n.stats.hp = 1.0;
                }
            }
            // `destlist`: the fast travel list open (F5), for its screenshot.
            if s.contains("destlist") {
                toggle_travel_menu(&mut world, vfs);
            }
            // `dest=11010984`: fast travel to the bonfire with that flag (as F5's list).
            if let Some(f) = s.split(',').find_map(|w| w.trim().strip_prefix("dest=")?.parse::<i64>().ok()) {
                world.fast_travel = travel_spots(vfs).iter().find(|b| b.flag == f).cloned();
                eprintln!("dest: bonfire {f} {}", world.fast_travel.as_ref().map_or("not found", |b| b.name.as_str()));
            }
            // `warp=1812996`: start at an MSB region (event triggers, arenas).
            if let Some(r) = s.split(',').find_map(|w| w.trim().strip_prefix("warp=")?.parse::<i64>().ok()).and_then(|e| host.regions.get(&e)) {
                if let Some((_, h)) = &mut world.hero {
                    h.body = Player::new([r.pos[0], r.pos[1] + 0.3, r.pos[2]]);
                    eprintln!("warp: hero at {:?}", r.pos);
                }
            }
            // `pos=-69.8:-43.3:-19.2`: put the hero at a world position.
            if let Some(p) = s.split(',').find_map(|w| {
                let v: Vec<f32> = w.trim().strip_prefix("pos=")?.split(':').filter_map(|x| x.parse().ok()).collect();
                (v.len() == 3).then(|| [v[0], v[1], v[2]])
            }) {
                if let Some((_, h)) = &mut world.hero {
                    h.body = Player::new([p[0], p[1] + 0.3, p[2]]);
                    eprintln!("pos: hero at {p:?}");
                }
            }
            // `face=90`: turn the hero and camera to a yaw in degrees (0 = +Z, 90 = +X).
            if let Some(yaw) = s.split(',').find_map(|w| w.trim().strip_prefix("face=")?.parse::<f32>().ok()) {
                if let Some((_, h)) = &mut world.hero {
                    h.facing = yaw.to_radians();
                    world.cam_yaw = h.facing;
                    world.cam_pitch = -0.1;
                }
            }
            // `cam=200`: swing only the camera to a yaw (e.g. to see the hero's front).
            if let Some(yaw) = s.split(',').find_map(|w| w.trim().strip_prefix("cam=")?.parse::<f32>().ok()) {
                world.cam_yaw = yaw.to_radians();
            }
            // `look=1811115`: turn the hero and camera towards an event object.
            if let Some(o) = s.split(',').find_map(|w| w.trim().strip_prefix("look=")?.parse::<i64>().ok()).and_then(|e| host.objects.get(&e).copied()) {
                let t = host.parts[o].0;
                if let Some((_, h)) = &mut world.hero {
                    h.facing = (t[0] - h.body.pos[0]).atan2(t[2] - h.body.pos[2]);
                    world.cam_yaw = h.facing;
                    world.cam_pitch = -0.1;
                    eprintln!("look: object part {o} at {t:?}");
                }
            }
            if s.contains("fight") {
                // Stand 1.8 m in front of the nearest animated hostile NPC, facing it.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |n: &Npc| (0..3).map(|k| (n.pos[k] - hp[k]).powi(2)).sum::<f32>();
                // `fight=c2230`: a specific character (by name prefix), from further away;
                // `behind`: stand behind it instead of in front.
                let only = s.split(',').find_map(|w| w.trim().strip_prefix("fight=")).map(str::to_string);
                // `near`: in sword reach of a named target.
                let gap = if only.is_some() && !s.contains("near") { 5.0 } else { 1.8 } * if s.contains("behind") { -1.0 } else { 1.0 };
                let target = world.npcs.iter().filter(|n| n.animated && n.enabled && n.stats.hostile && only.as_ref().map_or(!n.clips.attacks.is_empty(), |o| n.name.starts_with(o.as_str()))).min_by(|a, b| d2(a).total_cmp(&d2(b))).map(|n| (n.pos, n.facing, n.name.clone()));
                if let (Some((p, f, name)), Some((_, h))) = (target, &mut world.hero) {
                    h.body = Player::new([p[0] + f.sin() * gap, p[1] + 0.2, p[2] + f.cos() * gap]);
                    h.facing = f + std::f32::consts::PI;
                    world.cam_yaw = h.facing;
                    world.cam_pitch = -0.2;
                    eprintln!("fight: facing {name}");

                    if s.contains("solo") {
                        // Isolate the duel: disable every other NPC.
                        for n in world.npcs.iter_mut().filter(|n| n.name != name) {
                            n.enabled = false;
                        }
                    }
                    if s.contains("slay") {
                        // Film a death: the target dies at once (its death clip, fade, body).
                        if let Some(n) = world.npcs.iter_mut().find(|n| n.name == name) {
                            n.hurt(1.0e6);
                        }
                    }
                } else if let Some(o) = &only {
                    for n in world.npcs.iter().filter(|n| n.name.starts_with(o.as_str())) {
                        eprintln!("fight: {} not eligible (animated {} enabled {} hostile {})", n.name, n.animated, n.enabled, n.stats.hostile);
                    }
                }
            }
            if s.contains("treasure") {
                // Stand next to the nearest treasure that still has items.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |p: [f32; 3]| (0..3).map(|k| (p[k] - hp[k]).powi(2)).sum::<f32>();
                let t = host.treasures.iter().filter(|t| t.object.is_none() && t.lots.iter().any(|&l| opends::inventory::lot_available(&world.params, l, &talk.flags))).min_by(|a, b| d2(a.pos).total_cmp(&d2(b.pos))).map(|t| t.pos);
                if let (Some(p), Some((_, h))) = (t, &mut world.hero) {
                    h.body = Player::new([p[0] + 0.8, p[1] + 0.3, p[2]]);
                    eprintln!("treasure at {p:?}");
                }
            }
            if s.contains("backstab") {
                // Stand 1 m behind the nearest animated enemy, facing its back.
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |n: &Npc| (0..3).map(|k| (n.pos[k] - hp[k]).powi(2)).sum::<f32>();
                let target = world.npcs.iter().filter(|n| n.animated && n.clips.backstabbed.is_some()).min_by(|a, b| d2(a).total_cmp(&d2(b))).map(|n| (n.pos, n.facing, n.name.clone()));
                if let (Some((p, f, name)), Some((_, h))) = (target, &mut world.hero) {
                    h.body = Player::new([p[0] - f.sin() * 1.0, p[1] + 0.2, p[2] - f.cos() * 1.0]);
                    h.facing = f;
                    world.cam_yaw = f + 0.8;
                    world.cam_pitch = -0.2;
                    eprintln!("backstab: behind {name}");
                }
            }
            if s.contains("travel") {
                // Stand on the nearest walkable neighbour-only floor (beyond this map's edge).
                let hp = world.hero.as_ref().map(|(_, h)| h.body.pos).unwrap_or_default();
                let d2 = |p: [f32; 3]| (0..3).map(|k| (p[k] - hp[k]).powi(2)).sum::<f32>();
                let spot = neighbors
                    .iter()
                    .flat_map(|(_, r)| scene.tris[r.clone()].iter())
                    .filter(|t| {
                        let (u, v) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
                        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        n[1].abs() > 0.8 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
                    })
                    .map(|t| [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0])
                    .filter(|&c| opends::map::standing_in(&collider, own_tris, &neighbors, c).is_some())
                    .min_by(|a, b| d2(*a).total_cmp(&d2(*b)));
                if let (Some(p), Some((_, h))) = (spot, &mut world.hero) {
                    h.body = Player::new([p[0], p[1] + 0.3, p[2]]);
                    eprintln!("travel: placed on neighbour floor at {p:?}");
                }
            }
            let steps = (args.shot_time * 30.0) as usize;
            // Act during the last second (jumps: 0.25 s before the capture to catch the hero mid-air).
            // `levelup` presses 8 s early: he sits down before the bonfire's menu opens.
            let act = steps.saturating_sub(if s.contains("jump") { 8 } else if s.contains("levelup") || s.contains("attune") { steps.min(240) } else { steps.min(30) });
            let mut answered = false;
            let mut summoned = false;
            let mut clip_played = false;
            // `perishat=20`: the hero drops dead at 20 s (a death after a summon, say).
            let die_at = s.split(',').find_map(|w| w.trim().strip_prefix("perishat=")?.parse::<f32>().ok()).map(|t| (t * 30.0) as usize);
            // `resummonat=24`: human again at 24 s with `summon` armed again (the next attempt).
            let resummon_at = s.split(',').find_map(|w| w.trim().strip_prefix("resummonat=")?.parse::<f32>().ok()).map(|t| (t * 30.0) as usize);
            // `npchp=1010800:0.5@20`: that enemy's HP set to half at 20 s (a fight that has gone on).
            let npc_hp: Vec<(i32, f32, usize)> = s
                .split(',')
                .filter_map(|w| {
                    let (e, rest) = w.trim().strip_prefix("npchp=")?.split_once(':')?;
                    let (r, t) = rest.split_once('@')?;
                    Some((e.parse().ok()?, r.parse().ok()?, (t.parse::<f32>().ok()? * 30.0) as usize))
                })
                .collect();
            // `npcclip=c2300_0000:3009@1`: that NPC plays its clip a00_3009 at 1 s (an attack
            // to look at: the Titanite Demon's lightning).
            let npc_clips: Vec<(String, u32, usize)> = s
                .split(',')
                .filter_map(|w| {
                    let (name, rest) = w.trim().strip_prefix("npcclip=")?.split_once(':')?;
                    let (c, t) = rest.split_once('@')?;
                    Some((name.to_string(), c.parse().ok()?, (t.parse::<f32>().ok()? * 30.0) as usize))
                })
                .collect();
            // `cuttail=8`: every tail part (EMEVD CreateNpcPart) broken at 8 s, as if hit off.
            let cut_tail_at = s.split(',').find_map(|w| w.trim().strip_prefix("cuttail=")?.parse::<f32>().ok()).map(|t| (t * 30.0) as usize);
            // `goto=x:y:z`: run along the navmesh path to a point (the path is planned once).
            let mut route: Vec<[f32; 3]> = s
                .split(',')
                .find_map(|w| {
                    let v: Vec<f32> = w.trim().strip_prefix("goto=")?.split(':').filter_map(|x| x.parse().ok()).collect();
                    (v.len() == 3).then(|| [v[0], v[1], v[2]])
                })
                .and_then(|to| {
                    let from = world.hero.as_ref()?.1.body.pos;
                    let nav = navmesh.as_ref()?;
                    // Off the navmesh (e.g. in the neighbouring map): path to the closest mesh vertex,
                    // then straight on to the target.
                    let end = if nav.locate(to).is_some() {
                        to
                    } else {
                        let d = |p: &[f32; 3]| (0..3).map(|k| (p[k] - to[k]).powi(2)).sum::<f32>();
                        let c = *nav.verts.iter().min_by(|a, b| d(a).total_cmp(&d(b)))?;
                        eprintln!("goto: {to:?} is off the navmesh; nearest {c:?}");
                        c
                    };
                    // Triangle by triangle (centroids): the 2D funnel cuts through ramps that wind
                    // around rocks.
                    let r = nav.locate(from).zip(nav.locate(end)).and_then(|(a, b)| nav.corridor(a, b)).map(|c| c.iter().map(|&t| nav.centroid(t)).collect::<Vec<_>>()).map(|mut r| {
                        if end != to {
                            r.push(to);
                        }
                        r
                    });
                    eprintln!("goto: {} waypoints from {from:?} to {to:?}", r.as_ref().map_or(0, |r| r.len()));
                    r
                })
                .unwrap_or_default();
            // `go=4`: start running forward after 4 seconds (e.g. once a gate has opened).
            // Timed steps for multi-stage shots: `press=<s>` presses interact, `stop=<s>` stops
            // the latest `go=` run (both may repeat), `turn=<s>:<deg>` turns the hero and camera.
            let at = |key: &str| -> Vec<usize> { s.split(',').filter_map(|w| w.trim().strip_prefix(key)?.parse::<f32>().ok()).map(|t| (t * 30.0) as usize).collect() };
            let press_at = at("press=");
            // `swing=<s>`: a light attack at that time (may repeat), e.g. after `break`.
            let swing_at = at("swing=");
            let (go_at, stop_at) = (at("go="), at("stop="));
            // Running at frame i: the latest `go=` came after the latest `stop=`.
            let running = |i: usize| match (go_at.iter().filter(|&&g| g <= i).max(), stop_at.iter().filter(|&&e| e <= i).max()) {
                (Some(g), Some(e)) => g > e,
                (Some(_), None) => true,
                _ => false,
            };
            let turns: Vec<(usize, f32)> = s
                .split(',')
                .filter_map(|w| {
                    let (t, d) = w.trim().strip_prefix("turn=")?.split_once(':')?;
                    Some(((t.parse::<f32>().ok()? * 30.0) as usize, d.parse::<f32>().ok()?.to_radians()))
                })
                .collect();
            // `realtime`: pace the run at 30 fps, as in play (gives background loads real time).
            let realtime = s.contains("realtime");
            let mut tick = Instant::now();
            let mut sound_trace: Option<opends::audio::Audio> = None;
            for i in 0..steps {
                if realtime {
                    tick += Duration::from_secs_f32(1.0 / 30.0);
                    std::thread::sleep(tick.saturating_duration_since(Instant::now()));
                }
                // `--god` here too, as in play (it was only applied in the play loop).
                if let Some((_, h)) = &mut world.hero {
                    h.god = GOD.load(std::sync::atomic::Ordering::Relaxed);
                }
                let first = i == act;
                // `chase`: walk up to the nearest live boss and keep swinging at it.
                let mut mv = mv;
                if running(i) {
                    mv = [0.0, 1.0];
                }
                for &(t, yaw) in &turns {
                    if let (true, Some((_, h))) = (i == t, &mut world.hero) {
                        h.facing = yaw;
                        world.cam_yaw = yaw;
                        world.cam_pitch = -0.1;
                    }
                }
                if s.contains("peace") {
                    // Enemies stand still (route tests).
                    for n in &mut world.npcs {
                        n.ai = false;
                    }
                }
                while let (Some(w), Some((_, h))) = (route.first().copied(), &world.hero) {
                    if (w[0] - h.body.pos[0]).hypot(w[2] - h.body.pos[2]) > 0.6 {
                        break;
                    }
                    route.remove(0);
                }
                if let (Some(w), Some((_, h))) = (route.first().copied(), &mut world.hero) {
                    h.facing = (w[0] - h.body.pos[0]).atan2(w[2] - h.body.pos[2]);
                    world.cam_yaw = h.facing;
                    mv = [0.0, 1.0];
                    if i % 30 == 0 {
                        eprintln!("goto t={:.0} pos {:?} next {w:?} left {}", i as f32 / 30.0, h.body.pos, route.len());
                    }
                }
                let mut chase_swing = false;
                if s.contains("chase") {
                    let boss = world.npcs.iter().filter(|n| n.enabled && n.stats.boss && n.stats.hp > 0.0).map(|n| n.pos).next();
                    if let (Some(b), Some((_, h))) = (boss, &mut world.hero) {
                        let (dx, dz) = (b[0] - h.body.pos[0], b[2] - h.body.pos[2]);
                        h.facing = dx.atan2(dz);
                        world.cam_yaw = h.facing;
                        if dx.hypot(dz) > 2.5 {
                            mv = [0.0, 1.0];
                        } else {
                            chase_swing = i % 24 == 0;
                        }
                    }
                }
                let swing = chase_swing || (s.contains("fight") && !s.contains("guard") && !s.contains("parry") && i % 24 == 0) || (s.contains("break") && i == steps.saturating_sub(40)) || swing_at.contains(&i);
                let c = Controls {
                    mv,
                    sprint: s.contains("sprint") || s.contains("jump"),
                    roll: first && (s.contains("roll") || s.contains("jump")),
                    // `readmsg`: the action button once he stands (a floor message underfoot);
                    // `readmsg2` presses again 1 s later (it closes the message).
                    interact: (i == 3 && s.contains("climb")) || (i == 10 && s.contains("readmsg")) || (i == 40 && s.contains("readmsg2")),
                    // `estus`: drink 1 s before the capture; `estus=<s>`: at second s.
                    use_item: s.split(',').find_map(|w| w.trim().strip_prefix("estus=")?.parse::<f32>().ok()).map_or(i == act && s.contains("estus"), |t| i == (t * 30.0) as usize),
                    guard: s.contains("guard"),
                    lock: i == 0 && s.contains("lock"),
                    // `twohand`: Y at 1 s (once he stands), as DS1's two-hand toggle.
                    two_hand: i == 30 && s.contains("twohand"),
                    heavy: first && s.contains("heavy"),
                    attack: (first && s.contains("attack")) || swing || (i == 8 && s.contains("backstab")) || (s.contains("riposte") && world.npcs.iter().any(|n| n.riposte_open(&chars[n.chr].chr))),
                    parry: s.contains("parry") && world.npcs.iter().any(|n| {
                        // Press 0.1 s before an enemy swing's hit window opens.
                        let chr = &chars[n.chr].chr;
                        n.state == opends::actor::AiState::Attack
                            && chr.anims.clip_names.get(n.anim.clip).and_then(|c| chr.anims.events(c)).and_then(|e| e.events.iter().filter(|ev| ev.kind == 1).map(|ev| ev.start).reduce(f32::min)).is_some_and(|st| (0.07..0.11).contains(&(st - n.anim.time)))
                    }),
                    ..Default::default()
                };
                let press = (i == act || (s.contains("rest") && i == act + 10)) && (s.contains("door") || s.contains("bonfire") || s.contains("treasure")) && !s.contains("look");
                let press = press || press_at.contains(&i);
                let left = step_events(&mut vm, &mut host, &mut world, &mut talk.flags, c.interact || press, 1.0 / 30.0, &mut deaths, &collider);
                // `clip=a00_7151`: play one of the hero's clips once he stands (comparing poses
                // with the original's); tried each frame from the tenth until he can.
                let want_clip = s.split(',').find_map(|w| w.trim().strip_prefix("clip=")).filter(|_| i >= 10 && !clip_played);
                if let Some(name) = want_clip {
                    if let Some((ci, h)) = world.hero.as_mut() {
                        match chars[*ci].chr.anims.get(name) {
                            Some(k) if !h.clips.gestures.is_empty() => {
                                h.clips.gestures[0] = Some(k);
                                clip_played = h.gesture(0);
                                if clip_played {
                                    eprintln!("clip {name}: from frame {i}");
                                }
                            }
                            _ => {
                                eprintln!("clip {name}: not found");
                                clip_played = true;
                            }
                        }
                    }
                    refs = chars.iter().map(|g| &g.chr).collect();
                }
                if s.contains("levelup") {
                    if i == 0 {
                        world.progress.souls = 5000;
                    }
                    // The bonfire's menu: Level Up.
                    if world.bonfire_menu.take().is_some() {
                        world.level_menu = Some(Default::default());
                    }
                    if let Some(mut m) = world.level_menu.take() {
                        // Two points into Vitality, not yet accepted (DS1's now > after), and the
                        // menu stays open for the screenshot (`levelupask`: then ACCEPT's question).
                        m.input(&mut world.progress, 0, i32::from(m.pending[0] < 2), false, false);
                        if s.contains("levelupask") && m.pending[0] == 2 && m.confirm.is_none() {
                            m.sel = opends::progress::LevelMenu::rows(&world.progress) - 1;
                            m.input(&mut world.progress, 0, 0, true, false);
                        }
                        // `levelupleave`: B with the points pending (DS1 asks first).
                        if s.contains("levelupleave") && m.pending[0] == 2 && m.confirm.is_none() {
                            m.input(&mut world.progress, 0, 0, false, true);
                        }
                        world.level_menu = Some(m);
                    }
                }
                // `bonfirerest,attune`: the bonfire's Attune Magic (C05); `attune=<n>`: A on each
                // of the first n owned spells (attuned ones come out).
                if s.contains("attune") {
                    if world.bonfire_menu.is_some() {
                        world.open_attune();
                        let n: usize = s.split(',').find_map(|t| t.strip_prefix("attune=")).and_then(|x| x.parse().ok()).unwrap_or(0);
                        for id in opends::equip::owned_spells(&world.params, &world.inventory.items).into_iter().take(n) {
                            let _ = world.attune_toggle(id);
                        }
                    }
                }
                sync_events(&mut host, &ev_geo, &mut collider, &batches);
                let c = Controls { interact: left && c.interact, ..c };
                if s.contains("talk") {
                    // Press talk shortly before the last second, then let the line play
                    // (`talk=<id>`: press early and let the whole conversation play).
                    let press = if s.contains("talk=") { i == 15 } else { i + 30 == act.max(30) };
                    // `yes`: answer the first menu / Yes-No dialog with its first entry.
                    let press = press || (s.contains("yes") && talk.menu_open() && !std::mem::replace(&mut answered, true));
                    let hero = world.hero.as_ref().map(|(_, h)| (h.body.pos, h.dead()));
                    if let Some((hp, dead)) = hero {
                        talk.items = world.owned_items();
                        talk.update(&talk_npcs(&world), hp, dead, opends::talk::TalkButtons { interact: press, ..Default::default() }, 1.0 / 30.0);
                        for r in std::mem::take(&mut talk.item_requests) {
                            world.talk_item(r);
                        }
                    }
                }
                world.tick(c, 1.0 / 30.0, &refs, &collider);
                // `OPENDS_SOUND_TRACE=1`: the animation sounds and the bank that has each.
                if std::env::var_os("OPENDS_SOUND_TRACE").is_some() {
                    let trace = sound_trace.get_or_insert_with(|| opends::audio::Audio::new(Some(std::sync::mpsc::channel().0)));
                    for &(ci, kind, id, at) in &world.sounds {
                        let model = &chars[ci].chr.name;
                        let floor = (kind == 8).then(|| opends::game::ground_material(&collider, &world.hit_materials, at)).flatten();
                        let names = opends::audio::anim_sound_names(kind, id, floor);
                        if names.is_empty() {
                            eprintln!("sound t={:.2} {model} type {kind} id {id}: not played", i as f32 / 30.0);
                            continue;
                        }
                        let own = format!("frpg_{model}");
                        for b in [own.as_str(), opends::audio::MAIN_BANK] {
                            trace.load_bank(vfs, b);
                        }
                        let pick = names.iter().find_map(|n| [own.as_str(), opends::audio::MAIN_BANK].into_iter().find(|b| trace.has_event(b, n)).map(|b| format!("{b}/{n}")));
                        eprintln!("sound t={:.2} {model} {} at {:?}: {}", i as f32 / 30.0, names[0], at.map(|x| (x * 10.0).round() / 10.0), pick.as_deref().unwrap_or("MISSING"));
                    }
                }
                sync_breakables(&mut world, &scene.object_parts, &mut collider, &batches, &break_verts, &mut break_done);
                // `summon`: touch the first summon sign the scripts place and answer OK (once).
                if !summoned && s.split(',').any(|w| w.trim() == "summon") && !host.signs.is_empty() && host.summoning.is_none() && host.phantoms.is_empty() {
                    summoned = true;
                    host.sign_question = Some(0);
                    host.answer_sign(true);
                }
                if resummon_at == Some(i) {
                    world.progress.human = true;
                    summoned = false;
                }
                for (name, id, _) in npc_clips.iter().filter(|x| x.2 == i) {
                    if let Some(n) = world.npcs.iter_mut().find(|n| &n.name == name) {
                        let groups = [(n.anim_offset / 10000) as u32, 0];
                        match chars[n.chr].chr.anims.find(&groups, *id) {
                            Some(c) => {
                                n.anim.play(c, false, 0.1);
                                n.state = opends::actor::AiState::Attack;
                                n.forced = true;
                                logln!("npcclip: {name} plays {id}");
                            }
                            None => logln!("npcclip: {name} has no {id}"),
                        }
                    }
                    refs = chars.iter().map(|g| &g.chr).collect();
                }
                for &(e, r, _) in npc_hp.iter().filter(|x| x.2 == i) {
                    if let Some(n) = world.npcs.iter_mut().find(|n| n.entity == e) {
                        n.stats.hp = n.stats.max_hp * r;
                        logln!("npchp: {} at {:.0}/{:.0}", n.name, n.stats.hp, n.stats.max_hp);
                    }
                }
                if cut_tail_at == Some(i) {
                    for n in world.npcs.iter_mut() {
                        if let Some(k) = n.tail_part() {
                            n.parts[k].hp = 0.0;
                            logln!("cuttail: {} part {}", n.name, n.parts[k].id);
                        }
                    }
                }
                if die_at == Some(i) {
                    if let Some((_, h)) = &mut world.hero {
                        (h.hp, h.dead_time, h.action) = (0.0, 0.0, opends::actor::Action::Death);
                    }
                }
                if let (Some((_, h)), 0) = (&world.hero, i % 10) {
                    Prefetch::update(&mut prefetch, &scene.tris, &neighbors, &came_from, h.body.pos, &scene.connected_maps_at(&collider, h.body.pos), vfs, args);
                    Neighbour::sync(&mut neighbour, &mut prefetch, vfs, args.low);
                }
                if let Some(mut next) = travel(&mut host, &mut world, &talk.flags, &collider, own_tris, &neighbors, &map, 1.0 + i as f32 / 30.0) {
                    next.prefetched = prefetch.take();
                    next.came_from = map.clone();
                    Motion::carry(&mut next, &world, &chars);
                    eprintln!("travel: {} -> {}", map, next.map);
                    // The trip already happened: drop the placement tokens too, or the next map would
                    // put the hero back where this run started (and travel back).
                    let placed = ["travel", "dest=", "pos=", "face=", "warp=", "look=", "give=", "goto=", "wear=", "cycle=", "flag=", "clip="];
                    next.shot_input = Some(s.split(',').filter(|w| !placed.iter().any(|p| w.trim().starts_with(p))).collect::<Vec<_>>().join(","));
                    unsafe { free_gpu(&gl_tex, &[fb_diffuse, fb_normal, fb_black, white, sign_tex], &batches, &chars) };
    unsafe { free_gpu(&[], &fire_tex, std::slice::from_ref(&sign_quad), &[]) };
    unsafe { free_gpu(&[], &[], std::slice::from_ref(&flame_buf), &[]) };
    if let Some(n) = neighbour.take() {
        unsafe { n.free() };
    }
                    return Some(next);
                }
            }
            if let Some((_, h)) = &world.hero {
                eprintln!("end: hero at {:?} facing {:.0} cam {:.0}", h.body.pos, h.facing.to_degrees(), world.cam_yaw.to_degrees());
                // `showflags=11015101:11015102`: those event flags as the run ended.
                if let Some(ids) = s.split(',').find_map(|w| w.trim().strip_prefix("showflags=")) {
                    let v: Vec<(i64, bool)> = ids.split(':').filter_map(|x| x.parse().ok()).map(|id| (id, opends::event::flag(&talk.flags, id))).collect();
                    logln!("end: flags {v:?}");
                }
                let fx = opends::fx::effects(&host, &world, &talk.flags);
                logln!("end: bonfires {:?}, lit fires {:?}, signs {:?}", host.bonfires.iter().map(|b| (b.flag, host.parts.get(b.object).map(|p| p.0))).collect::<Vec<_>>(), fx.fires, fx.signs);
                // Human NPCs and bosses as they ended up (summoned phantoms, invaders).
                // `shownpc=1010801`: that NPC too, with its AI state and clip.
                let shown: Vec<i32> = s.split(',').filter_map(|w| w.trim().strip_prefix("shownpc=")?.parse().ok()).collect();
                for n in world.npcs.iter().filter(|n| n.human.is_some() || n.stats.boss || shown.contains(&n.entity)) {
                    logln!("end: {} entity {} enabled {} ally {} hostile {} hp {:.0} at {:?}", n.name, n.entity, n.enabled, n.ally, n.stats.hostile, n.stats.hp, n.pos);
                    if shown.contains(&n.entity) {
                        let clip = chars[n.chr].chr.anims.clip_names.get(n.anim.clip).cloned().unwrap_or_default();
                        logln!("end: {} state {:?} ai {} forced {} clip {clip} t {:.2}", n.name, n.state, n.ai, n.forced, n.anim.time);
                    }
                }
            }
            if s.contains("shop") {
                // Undead Merchant (male) lineup with enough souls to afford most of it, or
                // `shop=<first row>` (Andre: 1400) with `souls=<n>` and `shopsel=<row>`;
                // `shopask` asks (on CANCEL), `shopqty=<n>` for n, `shopok` with OK lit.
                let num = |key: &str| s.split(',').find_map(|w| w.trim().strip_prefix(key)?.parse::<i64>().ok());
                let first = num("shop=").unwrap_or(1100);
                world.progress.souls = num("souls=").unwrap_or(3000);
                world.open_shop(first, first + 99, &talk.flags);
                if let Some(m) = &mut world.shop {
                    m.sel = num("shopsel=").map_or(m.rows.len().saturating_sub(2), |i| i as usize);
                    m.ask = s.split(',').any(|w| w.trim() == "shopask").then_some(if s.contains("shopok") { 0 } else { 1 });
                    m.qty = num("shopqty=").unwrap_or(1).max(1);
                    m.note = s.split(',').any(|w| w.trim() == "shopshort").then_some(opends::game::INSUFFICIENT_SOULS);
                }
            }
            // `pad`: key guides with the pad's button icons.
            PAD_GLYPHS.store(s.split(',').any(|w| w.trim() == "pad"), std::sync::atomic::Ordering::Relaxed);
            // `status=<n>`: the status column's page n (Toggle Status).
            if let Some(n) = s.split(',').find_map(|w| w.trim().strip_prefix("status=")?.parse::<u8>().ok()) {
                world.status_page = n % 3;
            }
            if s.contains("equip") {
                // Equipment menu on the chest slot's item list (`equipslots`: on the slot list;
                // `equipweapon`: the right hand's list; `equipview=<n>`: the list's Toggle Display).
                world.equip_menu = Some(Default::default());
                // `equipslots`: the grid on the right hand's second weapon (the PTDE screenshot).
                let steps: &[(i32, i32, bool)] = if s.contains("equipslots") {
                    &[(0, 1, false)]
                } else if s.contains("equipweapon") {
                    &[(0, 0, true)]
                } else {
                    &[(2, 1, false), (0, 0, true)]
                };
                for &(nav, nav_x, confirm) in steps {
                    world.equip_input(nav, nav_x, confirm, false);
                }
                // `equipcell=<row>:<col>`: that grid cell's item list (`equipcell=1:2`: the arrows).
                if let Some((r, c)) = s.split(',').find_map(|w| w.trim().strip_prefix("equipcell=")?.split_once(':')).and_then(|(r, c)| Some((r.parse::<i32>().ok()?, c.parse::<i32>().ok()?))) {
                    world.equip_menu = Some(Default::default());
                    world.equip_input(r, c, true, false);
                }
                let views = s.split(',').find_map(|w| w.trim().strip_prefix("equipview=")?.parse::<u8>().ok()).unwrap_or(0);
                for _ in 0..views {
                    world.equip_input_remove(0, 0, false, false, true);
                }
                eprintln!("equipment: {:?} load {:?}", world.equipment.ids, world.load);
            }
            if s.contains("startmenu") || s.contains("startgest") {
                // The Start menu (`startmenu=<n>`: icon n selected); `startgest`: the gesture
                // list at Praise the Sun.
                world.start_menu = Some(Default::default());
                let n = s.split(',').find_map(|w| w.trim().strip_prefix("startmenu=")?.parse::<i32>().ok()).unwrap_or(0);
                world.start_menu_input(n, false, false);
                // `startstatus`: Status chosen (DS1's three-panel screen).
                if s.contains("startstatus") {
                    world.start_menu_input(0, true, false);
                }
                if s.contains("startgest") {
                    world.start_menu = None;
                    world.toggle_gestures();
                    world.start_menu_input(7, false, false);
                }
            }
            if s.contains("items") {
                // `items=<n>` selects row n.
                let n = s.split(',').find_map(|w| w.trim().strip_prefix("items=")?.parse::<usize>().ok()).unwrap_or(0);
                world.item_menu = Some(n.min(world.inventory.items.len().saturating_sub(1)));
                // `itemview`: Toggle Display, the selected item's details.
                world.item_view = s.contains("itemview");
                // `itemmenu=<k>`: DS1's item menu open, entry k lit; `itemdrop=<n>` its drop box
                // at n, `itemreset` the reset question.
                let num = |key: &str| s.split(',').find_map(|w| w.trim().strip_prefix(key)?.parse::<u32>().ok());
                if let Some(k) = num("itemmenu=") {
                    world.item_popup = Some(opends::game::ItemPopup::Menu(k as usize));
                }
                if let Some(n) = num("itemdrop=") {
                    world.item_popup = Some(opends::game::ItemPopup::Drop { n, ok: 0 });
                }
                if s.contains("itemreset") {
                    world.item_popup = Some(opends::game::ItemPopup::Reset { ok: 1 });
                }
                eprintln!("inventory: {:?}", world.inventory.items);
            }
            if s.contains("door") || s.contains("bonfire") || s.contains("treasure") || s.contains("chase") {
                eprintln!("souls {}", world.progress.souls);
                eprintln!("event ui: prompt {:?} messages {:?} banner {:?} flags on {}", host.ui.prompt, host.ui.messages, host.ui.banner, talk.flags.values().filter(|v| **v).count());
            }
            if let (Some((clip, t, name)), Some((ci, h))) = (&shot_clip, &mut world.hero) {
                let chr = &chars[*ci].chr;
                h.anim = opends::anim::Player::default();
                h.anim.play(*clip, false, 0.0);
                h.anim.time = *t;
                let pose = h.anim.pose(&chr.skeleton, &chr.anims.clips);
                world.hero_skin = opends::actor::world_skin(chr, &pose, &h.model());
                eprintln!("shot clip {name} at {t}s");
            }
            if let Some((_, h)) = &world.hero {
                eprintln!("hero: {:?} at {:?}, anim {} t={:.2}, hp {:.0}/{:.0}, stamina {:.0}", h.action, h.body.pos, chars[0].chr.anims.clip_names.get(h.anim.clip).map_or("-", |s| s.as_str()), h.anim.time, h.hp, h.max_hp, h.stamina);
            }
            for n in world.npcs.iter().filter(|n| n.engaged() || n.dead() || n.stats.hp < n.stats.max_hp) {
                eprintln!("npc {}: {:?} hp {:.0}/{:.0}, anim {} (offset {})", n.name, n.state, n.stats.hp, n.stats.max_hp, chars[n.chr].chr.anims.clip_names.get(n.anim.clip).map_or("-", |s| s.as_str()), n.anim_offset);
            }
            world.camera(&collider, dir_from_angles(world.cam_yaw, world.cam_pitch)).unwrap()
        } else {
            (player.eye(), player.view_dir())
        };
        // The hero's hollow or human look, as in the game loop.
        if let Some(ci) = world.hero.as_ref().map(|h| h.0) {
            chars[ci].chr.set_hollow(!world.progress.human);
        }
        let groups = world.hero.as_ref().and_then(|(_, h)| scene.display_groups_at(&collider, h.body.pos)).filter(|_| !args.all_groups).unwrap_or(opends::map::ALL_GROUPS);
        let envs = scene.envs_for_slot(vfs, &map, host.drawparam_slot);
        // `cutscene=180101@12.5`: that scene's frame at 12.5 s (no HUD).
        let cut_shot = args.shot_input.split(',').find_map(|w| w.trim().strip_prefix("cutscene=")).map(|w| {
            let (id, t) = w.split_once('@').unwrap_or((w, "0"));
            (id.parse::<i64>().unwrap_or(0), t.parse::<f32>().unwrap_or(0.0))
        });
        if let Some((id, t)) = cut_shot {
            if let Some(mut cs) = start_cutscene(id, vfs, &map, &world, &mut chars, args, white, fb_diffuse) {
                cs.step(t, &mut opends::audio::Audio::new(None));
                if let (Some(v), Some((cut, ct))) = (cs.pb.view(), cs.pb.cut()) {
                    eprintln!("cutscene shot: {} at {ct:.2}s, eye {:?} fov {:.2}, subtitle {:?}", cut.name, v.eye, v.fov, cs.subtitle());
                    cut_fov.set(Some(v.fov));
                    cut_up.set(std::env::var_os("OPENDS_CUT_WORLDUP").is_none().then_some(v.up));
                    let owned = cutscene_instances(&cs, &world, &chars);
                    let insts: Vec<(usize, &[Affine], [f32; 3], opends::actor::Look)> = owned.iter().map(|(c, s, p, a)| (*c, s.as_slice(), *p, *a)).collect();
                    chr_env.set(host.hero_env);
                    shadow_id.set(host.hero_shadow);
                    let (w, h) = window.drawable_size();
                    let frame = || draw(&chars, v.eye, v.forward, view_far(&map, args.far), &insts, opends::map::ALL_GROUPS, &envs, &host.parts_off, neighbour.as_ref(), &opends::fx::effects(&host, &world, &talk.flags));
                    if fixed_expo.is_none() {
                        let tm = tone_map_at(&envs, host.hero_env, scene.spawn_env);
                        for _ in 0..2 {
                            frame();
                            expo.set(tm.target(frame_luminance(w, h) / expo.get()));
                        }
                    }
                    let drawn = frame();
                    let mut l = Layers::default();
                    cutscene_rects(&mut l, &cs, w, h);
                    unsafe { hud.draw_layers(&mut gpu.hud_icons.borrow_mut(), &l, w, h) };
                    write_screenshot(path, w, h);
                    eprintln!("screenshot {path}: {w}x{h}, {drawn}/{} batches drawn", batches.len());
                    return None;
                }
            }
        }
        // `summonask`: the first sign's question on screen.
        if args.shot_input.split(',').any(|w| w.trim() == "summonask") && !host.signs.is_empty() {
            host.sign_question = Some(0);
        }
        // In play the neighbour shows up once its worker is done (well under a second).
        if let Some(p) = prefetch.as_mut() {
            p.wait();
        }
        Neighbour::sync(&mut neighbour, &mut prefetch, vfs, args.low);
        if let (Some(n), Some((_, h))) = (neighbour.as_mut(), world.hero.as_ref()) {
            n.groups = if args.all_groups { opends::map::ALL_GROUPS } else { scene.neighbour_groups_at(&collider, h.body.pos, &n.map).unwrap_or([0; 4]) };
            logln!("neighbour {} groups {:x?}", n.map, n.groups);
        }
        game_fov.set(world.cam_fovy);
        chr_env.set(host.hero_env);
        shadow_id.set(host.hero_shadow);
        let (w, h) = window.drawable_size();
        let frame = || draw(&chars, eye, dir, view_far(&map, args.far), &world.instances(), groups, &envs, &host.parts_off, neighbour.as_ref(), &opends::fx::effects(&host, &world, &talk.flags));
        // The eye as adapted after a while there (DS1's exposure settles in a second or two).
        if fixed_expo.is_none() {
            let tm = tone_map_at(&envs, host.hero_env, scene.spawn_env);
            for _ in 0..2 {
                frame();
                expo.set(tm.target(frame_luminance(w, h) / expo.get()));
            }
            eprintln!("exposure {:.3} (key {} lum {}-{})", expo.get(), tm.key, tm.min_lum, tm.max_lum);
        }
        let drawn = frame();
        if talk.ui != opends::talk::Dialogue::default() {
            eprintln!("talk ui: {:?}", talk.ui);
        }
        let mut hl = Layers { below: hud_rects(&world, w, h, &HudCam::new(eye, dir, world.cam_fovy, w, h, args.far, &collider)), ..Layers::default() };
        drb_bars(&mut hl, &world, w, h);
        quick_slots(&mut hl, &world, w, h);
        // Talk lists and the bonfire's menu cover the HUD's quick slots, as in DS1.
        let mut menus = progress_rects(&world, args.class, opends::equip::is_female(&world.params, args.class as i64), w, h);
        talk_rects(&mut menus, &talk.ui, host.ui.band(false).is_none(), w, h);
        bonfire_rects(&mut menus, &world, &talk, w, h);
        event_rects(&mut hl, &host, &world, &talk.text, talk.ui == opends::talk::Dialogue::default() && host.sign_question.is_none() && world.level_menu.is_none() && world.attune_menu.is_none() && world.bonfire_menu.is_none() && world.shop.is_none() && world.item_menu.is_none() && world.equip_menu.is_none() && world.start_menu.is_none(), w, h);
        unsafe {
            let mut icons = gpu.hud_icons.borrow_mut();
            hud.draw_layers(&mut icons, &hl, w, h);
            hud.draw_layers(&mut icons, &menus, w, h);
        }
        let quads = |l: &Layers| l.below.len() + l.icons.len() + l.above.len() + l.glyphs.len();
        eprintln!("hud quads: {} (menus {})", quads(&hl) + quads(&menus), quads(&menus));
        write_screenshot(path, w, h);
        eprintln!("screenshot {path}: {w}x{h}, {drawn}/{} batches drawn", batches.len());
        saver.finish(&map, &world, &talk.flags, args.class, "end");
        unsafe { free_gpu(&gl_tex, &[fb_diffuse, fb_normal, fb_black, white, sign_tex], &batches, &chars) };
    unsafe { free_gpu(&[], &fire_tex, std::slice::from_ref(&sign_quad), &[]) };
    unsafe { free_gpu(&[], &[], std::slice::from_ref(&flame_buf), &[]) };
    if let Some(n) = neighbour.take() {
        unsafe { n.free() };
    }
        return None;
    }

    let frame_budget = (args.fps > 0).then(|| Duration::from_secs_f64(1.0 / args.fps as f64));
    let mut last = Instant::now();
    // The eye adaptation's state: measured yet on this map, and seconds since.
    let (mut expo_set, mut expo_dt) = (false, 0.0f32);
    let (mut frames, mut acc, mut total, mut bench_time) = (0usize, 0.0f32, 0usize, 0.0f32);
    // Dark Souls style: tap the roll button to roll, hold it to sprint.
    let mut roll_held = 0.0f32;
    // The display groups of the collision the hero last stood on (everything until then).
    let mut draw_groups = opends::map::ALL_GROUPS;
    // The lighting of DrawParam bank slot `env_slot` (events switch it: Anor Londo's dusk).
    let (mut env_slot, mut envs) = (0u8, scene.envs.clone());
    let mut attack_was = false;
    let mut heavy_was = false;
    let mut interact_was = false;
    let mut item_was = false;
    let mut parry_was = false;
    let mut lock_was = false;
    let mut inv_was = false;
    let mut equip_was = false;
    let mut start_was = false;
    let mut back_was = false;
    // The cutscene playing (`remo`), and its skip button's last state.
    let mut cutscene: Option<Cutscene> = None;
    let mut skip_was = true;
    let mut gesture_was = false;
    let mut status_was = false;
    let mut page_was = [false; 2];
    let mut nav_was = 0;
    let mut nav_x_was = 0;
    let mut dpad_was = [false; 4];
    let session_start = Instant::now();
    let placed = carry.placed;
    host.cutscenes.extend(carry.cutscenes.drain(..).map(|id| (id, None)));
    let mut cues = opends::audio::Cues::default();
    let mut music = opends::audio::MusicPicker::default();
    // Looping ambience playing: (key, voice, emitter position). Zones are keyed by their event,
    // emitters by event and place.
    let mut ambience: Vec<(String, u32, Option<[f32; 3]>, Option<opends::fev::EventProps>)> = Vec::new();
    // The NPC line being spoken: (voice, speaker's place, bank, event).
    let mut talk_voice: Option<(u32, [f32; 3], String, String)> = None;
    // This area's sound banks: `frpg_m1x` (small, effects) in memory, `frpg_sm1x` (music,
    // voices) read per track. Other areas' banks go.
    // The DLC's Oolacile (m12_01) has its own (`fdlc_`).
    let set = if map.starts_with("m12_01") { "fdlc" } else { "frpg" };
    let (area_bank, music_bank) = (format!("{set}_m{}", &map[1..3]), format!("{set}_sm{}", &map[1..3]));
    {
        let mut a = gpu.audio.borrow_mut();
        if a.enabled() {
            a.retain_banks(&[opends::audio::MAIN_BANK, &area_bank, &music_bank]);
            a.load_bank(vfs, &area_bank);
            a.open_bank(vfs, &music_bank);
            // Each enemy model's own sounds (`frpg_c2500`: the hollows' steps and voices).
            for c in chars.iter().filter(|c| c.chr.name.starts_with('c') && c.chr.name != "c0000") {
                if vfs.read(&format!("/sound/frpg_{}.fev", c.chr.name)).is_ok() {
                    a.load_bank(vfs, &format!("frpg_{}", c.chr.name));
                }
            }
        }
    }
    let next = 'main: loop {
        let frame_start = Instant::now();
        let mut click = false;
        for e in events.poll_iter() {
            // The key guides follow the device last used.
            match e {
                Event::KeyDown { .. } => PAD_GLYPHS.store(false, std::sync::atomic::Ordering::Relaxed),
                Event::ControllerButtonDown { .. } => PAD_GLYPHS.store(true, std::sync::atomic::Ordering::Relaxed),
                Event::ControllerAxisMotion { value, .. } if value.unsigned_abs() > 16000 => PAD_GLYPHS.store(true, std::sync::atomic::Ordering::Relaxed),
                _ => {}
            }
            match e {
                Event::Quit { .. } => break 'main None,
                // Esc quits only the free camera; with the hero it is the Start menu / Back.
                Event::KeyDown { keycode: Some(Keycode::Escape), .. } if world.hero.is_none() => break 'main None,
                Event::KeyDown { keycode: Some(k), keymod, repeat: false, .. } if fullscreen_key(k, keymod) => toggle_fullscreen(&window),
                Event::KeyDown { keycode: Some(Keycode::F1), repeat: false, .. } => {
                    let on = !GOD.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
                    logln!("god mode {}", if on { "on" } else { "off" });
                }
                // Dev keys (docs/DEV_MODE.md): F2 hollow / human form, F3 humanity and souls, F4
                // every item, F6 every attribute at 99.
                Event::KeyDown { keycode: Some(Keycode::F2), repeat: false, .. } => {
                    world.progress.human = !world.progress.human;
                    dev_note(format!("{} form (F2)", if world.progress.human { "Human" } else { "Hollow" }));
                }
                Event::KeyDown { keycode: Some(Keycode::F3), repeat: false, .. } => {
                    world.progress.humanity = (world.progress.humanity + 10).min(99);
                    world.progress.souls += 10_000;
                    dev_note(format!("Humanity {}, souls {} (F3)", world.progress.humanity, world.progress.souls));
                }
                // Not with Alt: Alt+F4 closes the window on Windows.
                Event::KeyDown { keycode: Some(Keycode::F4), keymod, repeat: false, .. } if !keymod.intersects(sdl2::keyboard::Mod::LALTMOD | sdl2::keyboard::Mod::RALTMOD) => {
                    give_all(&mut world, false);
                }
                Event::KeyDown { keycode: Some(Keycode::F6), repeat: false, .. } => max_level(&mut world),
                // F5: fast travel to any bonfire (not over another menu).
                Event::KeyDown { keycode: Some(Keycode::F5), repeat: false, .. } if world.travel_menu.is_some() || (!menu_open(&world) && !talk.menu_open()) => {
                    toggle_travel_menu(&mut world, vfs);
                }
                Event::MouseMotion { xrel, yrel, .. } => {
                    if world.hero.is_some() {
                        world.cam_yaw += xrel as f32 * 0.0025;
                        world.cam_pitch = (world.cam_pitch - yrel as f32 * 0.0025).clamp(-1.2, 0.6);
                    } else {
                        player.yaw += xrel as f32 * 0.0025;
                        player.pitch = (player.pitch - yrel as f32 * 0.0025).clamp(-1.4, 1.4);
                    }
                }
                Event::MouseButtonDown { mouse_btn: sdl2::mouse::MouseButton::Left, .. } => click = true,
                _ => {}
            }
        }
        let now = Instant::now();
        let dt = (now - last).as_secs_f32().min(0.1);
        last = now;

        if let Some((_, h)) = &mut world.hero {
            h.god = GOD.load(std::sync::atomic::Ordering::Relaxed);
        }
        // The hero's hollow or human look follows the form (again after an equipment rebuild).
        let hollow = !world.progress.human;
        if let Some(ci) = world.hero.as_ref().map(|h| h.0).filter(|_| drawn_hollow != Some(hollow)) {
            chars[ci].chr.set_hollow(hollow);
            refs = chars.iter().map(|g| &g.chr).collect();
            drawn_hollow = Some(hollow);
        }
        let ks = events.keyboard_state();
        let key = |s: Scancode| ks.is_scancode_pressed(s) as i32 as f32;
        // The keyboard is DS1 PTDE's default PC layout (docs/DEV_MODE.md): W/A/S/D move, I/J/K/L
        // the camera (arrows too), Space roll / dash / backstep, H attack, U heavy attack, Left
        // Shift guard, Tab parry, Q action, E use item, O lock-on, R/F/C/V the quick-slot cross,
        // Left Ctrl walk, End (or Esc) the Start menu, G gestures. In menus: arrows (or W/A/S/D)
        // select, Enter / Q confirm, Backspace / Esc back, Page Down / Page Up the pages,
        // Insert Toggle Status, Delete Toggle Display / Unequip. The mouse turns the camera; left
        // click attacks, right click guards, middle click locks on.
        let down = |s: Scancode| ks.is_scancode_pressed(s);
        let arrows = [key(Scancode::Right) - key(Scancode::Left), key(Scancode::Up) - key(Scancode::Down)];
        let mut inp = Input {
            mv: [key(Scancode::D) - key(Scancode::A), key(Scancode::W) - key(Scancode::S)],
            look: [
                (key(Scancode::L) - key(Scancode::J) + arrows[0]).clamp(-1.0, 1.0),
                (key(Scancode::I) - key(Scancode::K) + arrows[1]).clamp(-1.0, 1.0),
            ],
            jump: down(Scancode::Space),
            run: down(Scancode::LShift),
        };
        let mut roll_btn = down(Scancode::Space);
        let mut attack_btn = down(Scancode::H);
        // Alt+Enter is fullscreen: then Enter is not the action and Alt not Toggle Status.
        let alt = down(Scancode::LAlt) || down(Scancode::RAlt);
        let enter = down(Scancode::Return) || down(Scancode::KpEnter);
        let mut interact_btn = down(Scancode::Q) || (enter && !alt);
        let mut item_btn = down(Scancode::E) || down(Scancode::Delete);
        let back_btn = down(Scancode::Backspace) || down(Scancode::Escape);
        let esc_btn = down(Scancode::Escape);
        // DS1 has no inventory or equipment key: both are on the Start menu.
        let (inv_btn, equip_btn) = (false, false);
        let mut start_btn = down(Scancode::End);
        // Gestures have their own button, as Select in DS1.
        let mut gesture_btn = down(Scancode::G);
        // LB / RB (Page Down / Page Up; Z / X too, Mac keyboards have no page keys): the Start
        // menu's icons, or its pages from the inventory, equipment, status and system screens.
        // Y (Insert, or Left Alt as DS1's two-hand button; T too, Macs have no Insert): Toggle
        // Status in the menus.
        let mut shoulder = [down(Scancode::PageDown) || down(Scancode::Z), down(Scancode::PageUp) || down(Scancode::X)];
        let mut status_btn = down(Scancode::Insert) || (down(Scancode::LAlt) && !enter) || down(Scancode::T);
        let mouse = events.mouse_state();
        let mut guard_btn = down(Scancode::LShift) || mouse.right();
        let mut parry_btn = down(Scancode::Tab);
        // Heavy attack (R2): U / pad RT.
        let mut heavy_btn = down(Scancode::U);
        let mut lock_btn = down(Scancode::O) || mouse.middle();
        let walk = down(Scancode::LCtrl);
        // D-pad up / down / left / right: spell, quick item, left and right weapon (R, F, C, V;
        // keys 1, 4, 2, 3 too). In menus only the pad's d-pad and the arrows navigate.
        let mut dpad = [[Scancode::R, Scancode::Num1], [Scancode::F, Scancode::Num4], [Scancode::C, Scancode::Num2], [Scancode::V, Scancode::Num3]].map(|k| down(k[0]) || down(k[1]));
        let mut pad_dpad = [false; 4];
        let mut quit_pad = false;
        for p in pads.iter() {
            use sdl2::controller::{Axis, Button};
            let ax = |a: Axis| {
                let v = p.axis(a) as f32 / 32767.0;
                if v.abs() < 0.2 { 0.0 } else { v }
            };
            inp.mv[0] += ax(Axis::LeftX);
            inp.mv[1] -= ax(Axis::LeftY);
            inp.look[0] += ax(Axis::RightX);
            inp.look[1] -= ax(Axis::RightY);
            inp.jump |= p.button(Button::A);
            inp.run |= p.button(Button::B) || p.button(Button::LeftStick);
            roll_btn |= p.button(Button::B);
            attack_btn |= p.button(Button::RightShoulder);
            interact_btn |= p.button(Button::A);
            item_btn |= p.button(Button::X);
            guard_btn |= p.button(Button::LeftShoulder);
            parry_btn |= ax(Axis::TriggerLeft) > 0.5;
            heavy_btn |= ax(Axis::TriggerRight) > 0.5;
            lock_btn |= p.button(Button::RightStick);
            for (k, b) in [Button::DPadUp, Button::DPadDown, Button::DPadLeft, Button::DPadRight].into_iter().enumerate() {
                dpad[k] |= p.button(b);
                pad_dpad[k] |= p.button(b);
            }
            quit_pad |= p.button(Button::Start) && p.button(Button::Back);
            start_btn |= p.button(Button::Start) && !p.button(Button::Back);
            gesture_btn |= p.button(Button::Back) && !p.button(Button::Start);
            shoulder[0] |= p.button(Button::LeftShoulder);
            shoulder[1] |= p.button(Button::RightShoulder);
            status_btn |= p.button(Button::Y);
        }
        if quit_pad {
            break None;
        }
        // Cutscenes the scripts queued for this map play one after another, the world paused;
        // Start / Esc / Enter / Q / pad A skips one, as DS1's Start does.
        if cutscene.is_none() {
            if let Some(i) = host.cutscenes.iter().position(|c| c.1.is_none()) {
                let (id, _) = host.cutscenes.remove(i);
                cutscene = start_cutscene(id, vfs, &map, &world, &mut chars, args, white, fb_diffuse);
                refs = chars.iter().map(|g| &g.chr).collect();
                skip_was = true;
                if let Some(cs) = &cutscene {
                    gpu.audio.borrow_mut().open_bank(vfs, &cs.bank);
                }
            }
        }
        let skip_btn = start_btn || esc_btn || interact_btn;
        if let Some(cs) = &mut cutscene {
            let mut a = gpu.audio.borrow_mut();
            cs.step(dt, &mut a);
            let skip = skip_btn && !skip_was;
            if skip || cs.pb.done() {
                logln!("cutscene scn{:06} {} at {:.1}s", cs.pb.scene.id, if skip { "skipped" } else { "ended" }, cs.pb.t);
                cs.stop(&mut a);
                let bank = std::mem::take(&mut cs.bank);
                let ended = cs.pb.scene.id;
                drop(a);
                cutscene = None;
                gpu.audio.borrow_mut().drop_bank(&bank);
                // Either ending (linking the fire, the Dark Lord): the credits roll, then the title.
                if opends::movie::ENDING_SCENES.contains(&ended) {
                    gpu.audio.borrow_mut().stop_all(0.5);
                    if args.movies && play_movie(opends::movie::ENDING, 0.0, args, vfs, gpu, events) == MovieEnd::Quit {
                        break None;
                    }
                    *quit_to_title = true;
                    break None;
                }
            }
            // Buttons held through the scene act only once released.
            (start_was, back_was, interact_was, attack_was) = (start_btn, back_btn, interact_btn, attack_btn);
        }
        skip_was = skip_btn;
        if cutscene.is_some() || host.cutscenes.iter().any(|c| c.1.is_none()) {
            // Paused: the scene drives the camera and the cast.
        } else if world.hero.is_some() {
            let mut roll = false;
            if roll_btn {
                roll_held += dt;
            } else {
                roll = roll_held > 0.0 && roll_held < 0.3;
                roll_held = 0.0;
            }
            let attack = (attack_btn && !attack_was) || click;
            attack_was = attack_btn;
            let heavy = heavy_btn && !heavy_was;
            heavy_was = heavy_btn;
            let interact = interact_btn && !interact_was;
            interact_was = interact_btn;
            let use_item = item_btn && !item_was;
            item_was = item_btn;
            let parry = parry_btn && !parry_was;
            parry_was = parry_btn;
            let lock = lock_btn && !lock_was;
            lock_was = lock_btn;
            let inv_toggle = inv_btn && !inv_was;
            inv_was = inv_btn;
            let equip_toggle = equip_btn && !equip_was;
            equip_was = equip_btn;
            let mut start_toggle = start_btn && !start_was;
            start_was = start_btn;
            // Backspace / Esc go back in a menu; with none open, Esc opens the Start menu.
            let back = back_btn && !back_was;
            back_was = back_btn;
            if back && (menu_open(&world) || talk.menu_open()) {
                roll = true;
            } else if back && esc_btn {
                start_toggle = true;
            }
            let gesture_toggle = gesture_btn && !gesture_was;
            gesture_was = gesture_btn;
            // Conversations get the talk button first; an open talk menu takes the stick and
            // the roll button (cancel) and freezes the hero.
            let dpad_press: [bool; 4] = std::array::from_fn(|i| dpad[i] && !dpad_was[i]);
            dpad_was = dpad;
            let menus = menu_open(&world) || talk.menu_open() || host.sign_question.is_some();
            if menus {
                inp.mv[0] += arrows[0];
                inp.mv[1] += arrows[1] + pad_dpad[0] as i32 as f32 - pad_dpad[1] as i32 as f32;
                // The arrows choose in a menu; the camera stays put.
                inp.look = [0.0; 2];
            }
            let nav_dir = if inp.mv[1] > 0.5 { -1 } else if inp.mv[1] < -0.5 { 1 } else { 0 };
            let nav = if nav_dir != nav_was { nav_dir } else { 0 };
            nav_was = nav_dir;
            // Left / right (stick, A/D, D-pad; LB/RB only on the Start menu's icons, elsewhere
            // they turn pages).
            let start_top = matches!(world.start_menu, Some(opends::game::StartMenu { page: opends::game::StartPage::Top, .. }));
            let page_press: [bool; 2] = std::array::from_fn(|i| shoulder[i] && !page_was[i]);
            page_was = shoulder;
            let status_press = status_btn && !status_was;
            status_was = status_btn;
            let nav_x_dir = if menus {
                let lr = if start_top { shoulder[1] as i32 as f32 - shoulder[0] as i32 as f32 } else { 0.0 };
                let x = inp.mv[0] + pad_dpad[3] as i32 as f32 - pad_dpad[2] as i32 as f32 + lr;
                if x > 0.5 { 1 } else if x < -0.5 { -1 } else { 0 }
            } else {
                0
            };
            let nav_x = if nav_x_dir != nav_x_was { nav_x_dir } else { 0 };
            nav_x_was = nav_x_dir;
            // LB / RB: the previous / next page (inventory, equipment, status, system), as the
            // header's icons; Y: the status column's next page.
            if !start_top && (page_press[0] || page_press[1]) && world.switch_page(if page_press[1] { 1 } else { -1 }) {
                logln!("menu page {:?}", world.menu_page());
            }
            if status_press && (world.item_menu.is_some() || world.equip_menu.is_some()) {
                world.toggle_status();
            }
            // Bonfire level-up menu: stick/W/S choose, E/A level up, roll button leaves; it
            // takes all hero input while open.
            // Inventory menu (Tab/I/Start): same navigation; E/A uses the selected item.
            let items_open = world.item_menu.is_some() || (inv_toggle && world.equip_menu.is_none());
            if inv_toggle && world.level_menu.is_none() && world.attune_menu.is_none() && world.equip_menu.is_none() {
                world.item_menu = if world.item_menu.is_some() { None } else { Some(0) };
                world.item_popup = None;
            } else if world.item_menu.is_some() {
                // R / pad X: DS1's Toggle Display (the list, or the selected item's details).
                world.item_view ^= use_item;
                world.item_menu_input(nav, nav_x, interact, roll);
            }
            // Equipment menu (C, or the Start menu): slots, then the items that fit; E/A picks, the roll
            // button goes back.
            let equip_open = world.equip_menu.is_some() || (equip_toggle && !talk.menu_open());
            if equip_toggle && world.level_menu.is_none() && world.attune_menu.is_none() && world.shop.is_none() && !talk.menu_open() {
                world.equip_menu = if world.equip_menu.is_some() { None } else { Some(Default::default()) };
                world.item_menu = None;
            } else if world.equip_menu.is_some() {
                // R / pad X: DS1's Remove on the grid.
                world.equip_input_remove(nav, nav_x, interact, roll, use_item);
            }
            // Start menu (Tab / Start): DS1's four icons Inventory, Equipment, Status, System,
            // chosen left / right; gestures on G / Select. It runs after the other menus so the
            // press that opens one isn't used inside it too.
            let start_open = world.start_menu.is_some() || start_toggle || gesture_toggle;
            let top = matches!(world.start_menu, Some(opends::game::StartMenu { page: opends::game::StartPage::Top, .. }));
            if start_toggle && world.start_menu.is_some() {
                world.start_menu = None;
            } else if start_toggle && !menu_open(&world) && !talk.menu_open() {
                world.start_menu = Some(Default::default());
            } else if gesture_toggle && !talk.menu_open() {
                world.toggle_gestures();
            } else if world.start_menu.is_some() && world.start_menu_input(if top { nav_x } else { nav }, interact, roll) {
                *quit_to_title = true;
                break None;
            }
            // Fast travel list (F5): up / down choose, E / A goes, the roll button or Esc closes.
            if let Some(sel) = world.travel_menu {
                let spots = travel_spots(vfs);
                if roll {
                    world.travel_menu = None;
                } else if interact {
                    world.travel_menu = None;
                    world.fast_travel = spots.get(sel).cloned();
                } else if nav != 0 && !spots.is_empty() {
                    world.travel_menu = Some((sel as i32 + nav).rem_euclid(spots.len() as i32) as usize);
                }
            }
            // The quick-slot cross, as in DS1 (not while a menu is open).
            if !menus && !menu_open(&world) {
                if dpad_press[0] && !world.equipment.cycle_spell() {
                    logln!("spell slot: {}", if world.equipment.current_spell().is_some() { "one spell attuned" } else { "no spells attuned" });
                }
                if dpad_press[1] {
                    world.cycle_quick();
                }
                if dpad_press[2] {
                    world.cycle_weapon(opends::equip::LEFT);
                }
                if dpad_press[3] {
                    world.cycle_weapon(opends::equip::RIGHT);
                }
            }
            if std::mem::take(&mut world.equip_changed) {
                reequip_hero(vfs, args, &mut world, &mut chars, &[fb_diffuse, fb_normal, fb_black, white], white, fb_diffuse);
                refs = chars.iter().map(|g| &g.chr).collect();
                drawn_hollow = None;
            }
            // Merchant menu (opened by a talk script): same navigation; E/A buys.
            let shop_open = world.shop.is_some();
            // Its "Purchase for N souls?" answers sit side by side (left/right); up/down set
            // the number.
            if shop_open && !world.shop_input(nav, nav_x, interact, roll, &mut talk.flags) {
                talk.close_shop();
            }
            // "Summon this phantom?": left/right choose, A answers, B declines.
            let asking = host.sign_question.is_some();
            if asking {
                if nav_x != 0 {
                    host.sign_sel ^= 1;
                }
                if interact {
                    host.answer_sign(host.sign_sel == 0);
                } else if roll {
                    host.answer_sign(false);
                }
                inp.mv = [0.0, 0.0];
                roll = false;
            }
            let in_menu = asking || world.level_menu.is_some() || world.attune_menu.is_some() || world.bonfire_menu.is_some() || world.resting.is_some() || items_open || shop_open || equip_open || start_open;
            if items_open || shop_open || equip_open || start_open {
                inp.mv = [0.0, 0.0];
                roll = false;
            }
            if let Some(mut m) = world.level_menu.take() {
                use opends::progress::MenuResult;
                // Y: DS1's Initialize.
                if status_press {
                    m.initialize();
                }
                match m.input(&mut world.progress, nav, nav_x, interact, roll) {
                    MenuResult::Closed => {}
                    MenuResult::Leveled => {
                        world.apply_progress();
                        world.level_menu = Some(m);
                    }
                    MenuResult::Open => world.level_menu = Some(m),
                }
                inp.mv = [0.0, 0.0];
                roll = false;
            } else if let Some(sel) = world.attune_menu {
                // Attune Magic (C05): up/down through the owned spells, A attunes or removes, B
                // goes back to the bonfire's menu.
                let spells = opends::equip::owned_spells(&world.params, &world.inventory.items);
                let sel = (sel as i32 + nav).clamp(0, spells.len().saturating_sub(1) as i32) as usize;
                world.attune_menu = Some(sel);
                if roll {
                    world.attune_menu = None;
                } else if interact {
                    if let Some(&id) = spells.get(sel) {
                        if let Err(e) = world.attune_toggle(id) {
                            logln!("attune {id}: {e:?}");
                            if e == opends::equip::AttuneError::NoRoom {
                                host.ui.message(opends::mapevent::Prompt::Text("Not enough attunement slots"));
                            }
                        }
                    }
                }
                inp.mv = [0.0, 0.0];
                roll = false;
            } else if let Some(sel) = world.bonfire_menu {
                // The bonfire's menu: Leave, Level Up, Attune Magic, Kindle, Reverse Hollowing.
                let entries = talk.bonfire_entries();
                let sel = (sel as i32 + nav).rem_euclid(entries.len().max(1) as i32) as usize;
                world.bonfire_menu = Some(sel);
                if roll {
                    world.leave_bonfire();
                } else if interact {
                    match entries.get(sel).map(|e| e.0) {
                        Some(1) => {
                            world.bonfire_menu = None;
                            world.resting = Some(sel);
                            world.level_menu = Some(Default::default());
                        }
                        Some(5) => world.open_attune(),
                        Some(11) => {
                            if world.progress.reverse_hollowing() {
                                world.apply_progress();
                            }
                        }
                        Some(8) => match opends::mapevent::kindle(&mut world, &host) {
                            Ok(level) => logln!("bonfire: kindled to {level}"),
                            Err(e) => {
                                logln!("bonfire: cannot kindle ({e:?})");
                                host.ui.message(opends::mapevent::Prompt::Text(match e {
                                    opends::progress::KindleError::Hollow => "Cannot kindle in Hollow form",
                                    opends::progress::KindleError::NoHumanity => "Insufficient humanity",
                                    opends::progress::KindleError::Full => "Cannot kindle further",
                                }));
                            }
                        },
                        Some(9) | None => world.leave_bonfire(),
                        Some(_) => logln!("bonfire: {} is not built yet", entries[sel].1),
                    }
                }
                inp.mv = [0.0, 0.0];
                roll = false;
            }
            let interact = interact || (args.bench > 0 && bench_press().iter().any(|&t| bench_time < t && bench_time + dt >= t));
            let (interact, attack, heavy, use_item, parry, lock) = if in_menu { (false, false, false, false, false, false) } else { (interact, attack, heavy, use_item, parry, lock) };
            let guard_btn = guard_btn && !in_menu;
            let menu = talk.menu_open();
            let (hero_pos, hero_dead) = world.hero.as_ref().map_or(([0.0; 3], false), |(_, h)| (h.body.pos, h.dead()));
            // A press while the item box is up only closes it (in the events' begin_frame): no
            // talk starts with it.
            let closes_box = interact && !host.ui.got.is_empty();
            let buttons = opends::talk::TalkButtons { interact: interact && !closes_box, nav: if menu { nav } else { 0 }, cancel: menu && roll };
            talk.items = world.owned_items();
            let used = talk.update(&talk_npcs(&world), hero_pos, hero_dead, buttons, dt);
            if let Some((first, last)) = talk.shop_request.take() {
                world.open_shop(first, last, &talk.flags);
            }
            // The scripts' item changes: the Fire Keeper takes a soul and reinforces the Estus.
            for r in std::mem::take(&mut talk.item_requests) {
                world.talk_item(r);
            }
            let interact = interact && !used;
            let interact = step_events(&mut vm, &mut host, &mut world, &mut talk.flags, interact, dt, &mut deaths, &collider);
            if host.rested {
                saver.pending = Some("bonfire rest");
            }
            sync_events(&mut host, &ev_geo, &mut collider, &batches);
            if let Some(mv) = bench_move().filter(|_| args.bench > 0) {
                inp.mv = mv;
            }
            // `OPENDS_BENCH_DIE=<s>`: the hero dies then (a respawn, maybe in another map).
            if args.bench > 0 && bench_die().is_some_and(|t| bench_time < t && bench_time + dt >= t) {
                if let Some((_, h)) = &mut world.hero {
                    h.hurt(1.0e6);
                }
            }
            if menu || talk.menu_open() {
                inp.mv = [0.0, 0.0];
                roll = false;
            }
            let attack = attack && !talk.menu_open();
            let heavy = heavy && !talk.menu_open();
            world.cam_yaw += inp.look[0] * 2.5 * dt;
            world.cam_pitch = (world.cam_pitch + inp.look[1] * 1.5 * dt).clamp(-1.2, 0.6);
            // Y outside the menus: two-hand the right weapon (DS1's Triangle / Y).
            let two_hand = status_press && !menus && !talk.menu_open();
            let c = Controls { mv: inp.mv, sprint: roll_held >= 0.3, walk, roll, attack, heavy, interact, use_item, guard: guard_btn, parry, lock, two_hand, cam_yaw: 0.0 };
            world.tick(c, dt, &refs, &collider);
            sync_breakables(&mut world, &scene.object_parts, &mut collider, &batches, &break_verts, &mut break_done);
            if let Some(g) = world.hero.as_ref().filter(|(_, h)| h.body.grounded && !args.all_groups).and_then(|(_, h)| scene.display_groups_at(&collider, h.body.pos)) {
                if g != draw_groups {
                    logln!("draw groups {g:x?}");
                }
                draw_groups = g;
            }
            if let (Some(n), Some((_, h))) = (neighbour.as_mut(), world.hero.as_ref()) {
                if args.all_groups {
                    n.groups = opends::map::ALL_GROUPS;
                } else if let Some(g) = h.body.grounded.then(|| scene.neighbour_groups_at(&collider, h.body.pos, &n.map)).flatten() {
                    n.groups = g;
                }
            }
            if let Some((_, h)) = &mut world.hero {
                if h.body.pos[1] < scene.bounds.0[1] - 100.0 {
                    logln!("fell out of the world; respawning");
                    let (p, f) = hero_spawn.unwrap();
                    h.body = Player::new(p);
                    h.facing = f;
                }
            }
        } else {
            player.step(inp, dt, &collider);
            if player.pos[1] < scene.bounds.0[1] - 100.0 {
                logln!("fell out of the world; respawning");
                player = Player::new(scene.spawn);
            }
            world.tick(Controls::default(), dt, &refs, &collider);
        }
        let (eye, dir) = world.camera(&collider, dir_from_angles(world.cam_yaw, world.cam_pitch)).unwrap_or((player.eye(), player.view_dir()));
        game_fov.set(world.cam_fovy);
        if host.drawparam_slot != env_slot {
            logln!("drawparam bank slot {}", host.drawparam_slot);
            env_slot = host.drawparam_slot;
            envs = scene.envs_for_slot(vfs, &map, env_slot);
        }
        let in_scene = if let Some((cs, view)) = cutscene.as_ref().and_then(|cs| Some((cs, cs.pb.view()?))) {
            // The scene's camera and cast, no HUD.
            cut_fov.set(Some(view.fov));
            cut_up.set(Some(view.up));
            let owned = cutscene_instances(cs, &world, &chars);
            let insts: Vec<(usize, &[Affine], [f32; 3], opends::actor::Look)> = owned.iter().map(|(c, s, p, a)| (*c, s.as_slice(), *p, *a)).collect();
            chr_env.set(host.hero_env);
            shadow_id.set(host.hero_shadow);
            draw(&chars, view.eye, view.forward, view_far(&map, args.far), &insts, opends::map::ALL_GROUPS, &envs, &host.parts_off, neighbour.as_ref(), &opends::fx::effects(&host, &world, &talk.flags));
            cut_fov.set(None);
            cut_up.set(None);
            true
        } else {
            chr_env.set(host.hero_env);
            shadow_id.set(host.hero_shadow);
            draw(&chars, eye, dir, view_far(&map, args.far), &world.instances(), draw_groups, &envs, &host.parts_off, neighbour.as_ref(), &opends::fx::effects(&host, &world, &talk.flags));
            false
        };
        let (w, h) = window.drawable_size();
        // DS1's eye adaptation, from the frame before the HUD: set at once on arrival, then
        // eased at the ToneMapBank row's speed.
        if fixed_expo.is_none() {
            expo_dt += dt;
            if !expo_set || expo_dt >= EXPOSURE_PERIOD {
                let tm = tone_map_at(&envs, host.hero_env, scene.spawn_env);
                let lum = frame_luminance(w, h) / expo.get();
                expo.set(if expo_set { tm.adapt(expo.get(), lum, expo_dt) } else { tm.target(lum) });
                (expo_set, expo_dt) = (true, 0.0);
            }
        }
        let mut hl = Layers { below: hud_rects(&world, w, h, &HudCam::new(eye, dir, world.cam_fovy, w, h, args.far, &collider)), ..Layers::default() };
        drb_bars(&mut hl, &world, w, h);
        quick_slots(&mut hl, &world, w, h);
        // Talk lists and the bonfire's menu cover the HUD's quick slots, as in DS1.
        let mut menus = progress_rects(&world, args.class, opends::equip::is_female(&world.params, args.class as i64), w, h);
        talk_rects(&mut menus, &talk.ui, host.ui.band(false).is_none(), w, h);
        bonfire_rects(&mut menus, &world, &talk, w, h);
        event_rects(&mut hl, &host, &world, &talk.text, talk.ui == opends::talk::Dialogue::default() && host.sign_question.is_none() && world.level_menu.is_none() && world.attune_menu.is_none() && world.bonfire_menu.is_none() && world.shop.is_none() && world.item_menu.is_none() && world.equip_menu.is_none() && world.start_menu.is_none(), w, h);
        if !in_scene {
            unsafe {
                let mut icons = gpu.hud_icons.borrow_mut();
                hud.draw_layers(&mut icons, &hl, w, h);
                hud.draw_layers(&mut icons, &menus, w, h);
            }
        } else if let Some(cs) = &cutscene {
            let mut l = Layers::default();
            cutscene_rects(&mut l, cs, w, h);
            unsafe { hud.draw_layers(&mut gpu.hud_icons.borrow_mut(), &l, w, h) };
        }
        window.gl_swap_window();
        if let Some(budget) = frame_budget {
            let spent = frame_start.elapsed();
            if spent < budget {
                std::thread::sleep(budget - spent);
            }
        }

        frames += 1;
        total += 1;
        acc += dt;
        bench_time += dt;
        if acc >= 2.0 {
            // Third person moves the hero's body; `player` is only the --first-person free-walk camera.
            let pos = world.hero.as_ref().map_or(player.pos, |(_, h)| h.body.pos);
            logln!("{:.1} fps, pos {:?}", frames as f32 / acc, pos);
            frames = 0;
            acc = 0.0;
        }
        if args.bench > 0 && total >= args.bench {
            eprintln!("bench: {total} frames, {:.1} fps average", total as f32 / bench_time.max(1e-3));
            break None;
        }
        if let (Some((_, h)), 0) = (&world.hero, total % 10) {
            Prefetch::update(&mut prefetch, &scene.tris, &neighbors, &came_from, h.body.pos, &scene.connected_maps_at(&collider, h.body.pos), vfs, args);
            Neighbour::sync(&mut neighbour, &mut prefetch, vfs, args.low);
        }
        {
            let mut a = gpu.audio.borrow_mut();
            if a.enabled() {
                let trace = std::env::var_os("OPENDS_SOUND_TRACE").is_some();
                for (name, gain) in cues.update(opends::audio::Snap::of(&world)) {
                    if trace {
                        eprintln!("sound: cue {name} gain {gain:.3}");
                    }
                    a.play(opends::audio::MAIN_BANK, name, gain, 0.0);
                }
                // The animations' sounds (TAE): steps, swings, voices; at each event's own volume
                // and 3D distances from the camera (FEV, `sound_gain`), panned by side.
                let right = { let l = (dir[0] * dir[0] + dir[2] * dir[2]).sqrt().max(1e-4); [dir[2] / l, 0.0, -dir[0] / l] };
                for (ci, kind, id, at) in std::mem::take(&mut world.sounds) {
                    let d = [at[0] - eye[0], at[1] + 1.0 - eye[1], at[2] - eye[2]];
                    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    let own = chars.get(ci).map_or(String::new(), |c| format!("frpg_{}", c.chr.name));
                    // Steps sound by the floor under them (water wades, the swamp squelches).
                    let floor = (kind == 8).then(|| opends::game::ground_material(&collider, &world.hit_materials, at)).flatten();
                    let pick = opends::audio::pick_anim_sound(kind, id, floor, &[own.as_str(), opends::audio::MAIN_BANK, area_bank.as_str()], |b, n| a.has_event(b, n));
                    let Some((bank, name)) = pick else { continue };
                    let gain = CHARACTER_SOUND_GAIN * sound_gain(a.event_props(&bank, &name), dist, if kind == 8 { 0.45 } else { 0.8 }, 30.0);
                    if gain < 0.005 {
                        continue;
                    }
                    let pan = 0.7 * (d[0] * right[0] + d[2] * right[2]) / dist.max(1.0);
                    if trace {
                        eprintln!("sound: {bank}/{name} gain {gain:.3} at {dist:.1} m");
                    }
                    a.play_event_at(&bank, &name, gain, pan);
                }
                // Blows: each hit's sound by the weapon's and the target's materials, where it lands.
                for (name, at) in std::mem::take(&mut world.hit_sounds) {
                    let d = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
                    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    let bank = opends::audio::MAIN_BANK;
                    if !a.has_event(bank, &name) {
                        continue;
                    }
                    let gain = CHARACTER_SOUND_GAIN * sound_gain(a.event_props(bank, &name), dist, 0.8, 30.0);
                    let pan = 0.7 * (d[0] * right[0] + d[2] * right[2]) / dist.max(1.0);
                    if trace {
                        eprintln!("sound: hit {name} gain {gain:.3} at {dist:.1} m");
                    }
                    a.play_event_at(bank, &name, gain, pan);
                }
                // NPCs speak their lines (TalkParam `voiceId`, streamed from the `sm` bank of
                // the voice's area) from where they stand; the subtitle stays while the voice
                // lasts. A new line, the end or a skip cuts the last one.
                let mix = |a: &mut opends::audio::Audio, at: [f32; 3], bank: &str, event: &str| {
                    let d = [at[0] - eye[0], at[1] + 1.5 - eye[1], at[2] - eye[2]];
                    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    let gain = VOICE_GAIN * sound_gain(a.event_props(bank, event), dist, 0.8, 27.0);
                    (gain, 0.7 * (d[0] * right[0] + d[2] * right[2]) / dist.max(1.0))
                };
                if std::mem::take(&mut talk.voice_cut) {
                    if let Some((v, ..)) = talk_voice.take() {
                        a.stop(v, 0.1);
                    }
                }
                if let Some(req) = talk.voice_request.take() {
                    let event = opends::talk::voice_event(req.voice);
                    let bank = opends::talk::voice_banks(req.voice).into_iter().find(|b| a.open_bank(vfs, b) && a.has_event(b, &event));
                    match bank {
                        Some(bank) => {
                            let (gain, pan) = mix(&mut a, req.pos, &bank, &event);
                            if let Some((v, secs)) = a.play_event_at(&bank, &event, gain, pan) {
                                if trace {
                                    eprintln!("sound: voice {bank}/{event} {secs:.2}s gain {gain:.3}");
                                }
                                talk.hold_line(req.npc, secs + LINE_GAP);
                                a.forget(&bank, &event);
                                talk_voice = Some((v, req.pos, bank, event));
                            }
                        }
                        None => logln!("talk: voice {event} not found"),
                    }
                }
                if let Some((v, at, bank, event)) = &talk_voice {
                    let (gain, pan) = mix(&mut a, *at, bank, event);
                    a.set_gain(*v, gain, pan);
                }
            }
            let requests = std::mem::take(&mut host.sound_requests);
            if a.enabled() {
                // Map music: whichever switched-on BGM region the hero is in (Firelink's theme,
                // boss fights); none = silence, as in DS1's open areas.
                let hero = world.hero.as_ref().map(|(_, h)| h.body.pos);
                match music.update(hero.and_then(|p| host.music(p)), dt) {
                    Some(n) if a.music_name() != Some(n) => a.music(&music_bank, n, MUSIC_GAIN, 2.0),
                    None if a.music_name().is_some() => a.stop_music(3.0),
                    _ => {}
                }
                // Ambience: the beds of the zones the hero stands in, cross-faded as he walks,
                // and the nearest point sources (a fire, frogs), louder as he nears them.
                let mut want: Vec<(String, String, Option<[f32; 3]>)> = hero.map(|p| host.ambience(p)).unwrap_or_default().into_iter().map(|e| (e.clone(), e, None)).collect();
                if let Some(p) = hero {
                    want.extend(host.emitters(p, EMITTER_RANGE).into_iter().take(MAX_EMITTERS).map(|(e, at, _)| (format!("{e}@{:.1},{:.1},{:.1}", at[0], at[1], at[2]), e, Some(at))));
                }
                ambience.retain(|(k, v, _, _)| {
                    let keep = want.iter().any(|w| &w.0 == k);
                    if !keep {
                        a.stop(*v, 2.0);
                    }
                    keep
                });
                let new: Vec<_> = want.iter().filter(|w| !ambience.iter().any(|x| x.0 == w.0)).collect();
                for (key, e, at) in new {
                    let Some(bank) = [&area_bank, &music_bank].into_iter().find(|b| a.has_event(b, e)) else { continue };
                    let props = a.event_props(bank, e);
                    // A bed at its own volume; a point source starts silent and is set below.
                    let gain = if at.is_some() { 1e-3 } else { props.map_or(AMBIENCE_GAIN, |p| p.volume) };
                    if let Some(v) = a.loop_event(bank, e, gain, 2.0) {
                        logln!("ambience {key} from {bank} at {gain:.3} ({props:?})");
                        ambience.push((key.clone(), v, *at, props));
                    }
                }
                let right = { let l = (dir[0] * dir[0] + dir[2] * dir[2]).sqrt().max(1e-4); [dir[2] / l, 0.0, -dir[0] / l] };
                for (_, v, at, props) in &ambience {
                    if let (Some(at), Some(p)) = (at, hero) {
                        let d = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
                        let dist = ((at[0] - p[0]).powi(2) + (at[1] - p[1]).powi(2) + (at[2] - p[2]).powi(2)).sqrt();
                        let pan = 0.7 * (d[0] * right[0] + d[2] * right[2]) / (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0);
                        a.set_gain(*v, sound_gain(*props, dist, AMBIENCE_GAIN, EMITTER_RANGE), pan);
                    }
                }
                // Event sounds (`PlaySe`), quieter with distance.
                for (name, at) in requests {
                    let d = match (at, hero) {
                        (Some(s), Some(h)) => ((s[0] - h[0]).powi(2) + (s[1] - h[1]).powi(2) + (s[2] - h[2]).powi(2)).sqrt(),
                        _ => 0.0,
                    };
                    let bank = if a.has_sample(&area_bank, &name) { area_bank.clone() } else { music_bank.clone() };
                    let gain = sound_gain(a.event_props(&bank, &name), d, 0.8, 40.0);
                    if gain > 0.005 {
                        a.play(&bank, &name, gain, 0.0);
                    }
                }
            }
        }
        saver.update(&map, &world, &talk.flags, args.class, host.riding(&scene));
        if placed && session_start.elapsed() < Duration::from_secs(3) {
            host.warp = host.warp.take().filter(|(m, _)| *m != map);
            host.cutscenes.retain(|c| c.1.is_some());
        }
        // A scripted warp waits for this map's cutscenes.
        if cutscene.is_some() || host.cutscenes.iter().any(|c| c.1.is_none()) {
            continue;
        }
        if let Some(mut next) = travel(&mut host, &mut world, &talk.flags, &collider, own_tris, &neighbors, &map, session_start.elapsed().as_secs_f32()) {
            next.prefetched = prefetch.take();
            next.came_from = map.clone();
            Motion::carry(&mut next, &world, &chars);
            break Some(next);
        }
    };
    if next.is_none() {
        saver.finish(&map, &world, &talk.flags, args.class, "quit");
    }
    for (_, v, _, _) in ambience {
        gpu.audio.borrow_mut().stop(v, 1.5);
    }
    unsafe { free_gpu(&gl_tex, &[fb_diffuse, fb_normal, fb_black, white, sign_tex], &batches, &chars) };
    unsafe { free_gpu(&[], &fire_tex, std::slice::from_ref(&sign_quad), &[]) };
    unsafe { free_gpu(&[], &[], std::slice::from_ref(&flame_buf), &[]) };
    if let Some(n) = neighbour.take() {
        unsafe { n.free() };
    }
    next
}

/// Releases a map session's GPU buffers and textures.
unsafe fn free_gpu(tex: &[u32], extra: &[u32], batches: &[GpuBatch], chars: &[GpuChar]) {
    unsafe {
        gl::DeleteTextures(tex.len() as i32, tex.as_ptr());
        gl::DeleteTextures(extra.len() as i32, extra.as_ptr());
        for b in batches {
            gl::DeleteBuffers(2, [b.vbo, b.ibo].as_ptr());
        }
        for c in chars {
            free_char(c, extra);
        }
    }
}

/// Releases one character's buffers and textures (`shared`: fallbacks other users keep).
unsafe fn free_char(c: &GpuChar, shared: &[u32]) {
    unsafe {
        let mut t: Vec<u32> = c.tex.iter().copied().filter(|t| !shared.contains(t)).collect();
        t.sort_unstable();
        t.dedup();
        gl::DeleteTextures(t.len() as i32, t.as_ptr());
        for b in &c.batches {
            gl::DeleteBuffers(2, [b.vbo, b.ibo].as_ptr());
        }
    }
}

/// After an equipment change: rebuilds the hero's model for the new gear and swaps its GPU
/// copy (the uploaded one has no vertices or pixels left; skeleton and animations carry over).
fn reequip_hero(vfs: &Vfs, args: &Args, world: &mut World, chars: &mut [GpuChar], shared: &[u32], white: u32, fallback: u32) {
    let Some(ci) = world.hero.as_ref().map(|h| h.0) else { return };
    let t = Instant::now();
    let mut chr = std::mem::take(&mut chars[ci].chr);
    match world.rebuild_hero(vfs, &mut chr, args.class, args.chr_tex) {
        Ok(()) => unsafe {
            free_char(&chars[ci], shared);
            chars[ci] = upload_char(chr, args.low, white, fallback);
            eprintln!("equipment: hero rebuilt for {:?} in {:.2}s", world.equipment.ids, t.elapsed().as_secs_f32());
        },
        Err(e) => {
            eprintln!("equipment: hero model for {:?}: {e}", world.equipment.ids);
            chars[ci].chr = chr;
        }
    }
}

/// The hero's carried state for the next map.
fn hero_state(world: &World, flags: &opends::talk::Flags) -> Option<HeroState> {
    let (_, h) = world.hero.as_ref()?;
    Some(HeroState {
        home: world.home.clone(),
        effects: Some(h.effects.clone()),
        progress: world.progress.clone(),
        inventory: world.inventory.clone(),
        equipment: world.equipment,
        flags: flags.clone(),
        hp: h.hp,
        estus: h.estus.charges,
        estus_max: h.estus.max,
        deaths: world.deaths,
        cam: (world.cam_yaw, world.cam_pitch),
        motion: None,
        fill_items: false,
        fill_spells: false,
    })
}

/// Map change requested this frame: an event `WarpPlayer`, or the hero standing on a
/// neighbouring map's floor (after 1 s in this map, grounded and alive).
#[allow(clippy::too_many_arguments)]
fn travel(host: &mut opends::mapevent::Host, world: &mut World, flags: &opends::talk::Flags, collider: &Collider, own: usize, neighbors: &[(String, std::ops::Range<usize>)], map: &str, t: f32) -> Option<Carry> {
    // Dev fast travel (F5): to the bonfire, which becomes the place to come back to.
    if let Some(b) = world.fast_travel.take() {
        logln!("travel: fast travel to {} ({}, bonfire {})", b.name, b.map, b.flag);
        dev_note(format!("Fast travel: {} (F5)", b.name));
        world.home = Some(opends::game::Home { map: b.map.clone(), pos: b.arrive, facing: b.facing });
        // The camera behind him, looking at the bonfire (carried to the next map too).
        (world.cam_yaw, world.cam_pitch) = (b.facing, -0.2);
        if b.map == map {
            if let Some((_, h)) = &mut world.hero {
                h.body = Player::new([b.arrive[0], b.arrive[1] + 0.1, b.arrive[2]]);
                h.facing = b.facing;
            }
            return None;
        }
        // Placed on purpose, as `--at`: the map's opening scripts don't move him (the Asylum's
        // intro would put a new character in the cell).
        return Some(Carry { map: b.map, arrive: Some((b.arrive, b.facing)), state: hero_state(world, flags), placed: true, ..Default::default() });
    }
    if let Some(home) = world.warp_trip.take() {
        logln!("travel: home to the bonfire in {}", home.map);
        return Some(Carry { map: home.map.clone(), arrive: Some((home.pos, home.facing)), state: hero_state(world, flags), ..Default::default() });
    }
    if let Some(home) = world.respawn_trip() {
        logln!("travel: respawn at the bonfire in {}", home.map);
        return Some(Carry { map: home.map.clone(), arrive: Some((home.pos, home.facing)), state: hero_state(world, flags), respawned: true, ..Default::default() });
    }
    if let Some((m, region)) = host.warp.take() {
        if m == map {
            // Same map: move the hero to the region.
            let p = host.regions.get(&region).map(|r| (r.pos, r.rot[1].to_radians() + std::f32::consts::PI));
            if let (Some((p, f)), Some((_, h))) = (p, &mut world.hero) {
                h.body = Player::new([p[0], p[1] + 0.3, p[2]]);
                h.facing = f;
            }
            return None;
        }
        logln!("travel: warp to {m} (region {region})");
        let cutscenes = host.cutscenes.iter().filter(|c| c.1.as_deref() == Some(m.as_str())).map(|c| c.0).collect();
        return Some(Carry { map: m, region: Some(region), state: hero_state(world, flags), cutscenes, ..Default::default() });
    }
    let (_, h) = world.hero.as_ref()?;
    if t < 1.0 || h.dead() || !h.body.grounded {
        return None;
    }
    let m = opends::map::standing_in(collider, own, neighbors, h.body.pos)?;
    logln!("travel: crossed into {m} at {:?}", h.body.pos);
    Some(Carry { map: m.to_string(), arrive: Some((h.body.pos, h.facing)), state: hero_state(world, flags), ..Default::default() })
}
