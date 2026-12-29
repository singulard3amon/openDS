//! The game's own fonts: FromSoftware CCM glyph tables (Dark Souls' version 0x10001) and their
//! TPF texture pages, `/font/<Language>/dsfont24` (menus, HUD) and `talkfont24` (subtitles).
//!
//! A CCM file is a header, code groups and glyphs:
//! - header: u32 version (0x10001), u32 file size, u16 line height, u16 texture width and
//!   height, u16 (32), u16 group count, u16 glyph count, u32 group offset, u32 glyph offset,
//!   u16 (1), u16 texture page count;
//! - group (12 bytes): i32 first code, i32 last code, i32 index of the first code's glyph;
//! - glyph (24 bytes): f32 u0, v0, u1, v1 (its cell on the page), i16 pre-space, i16 width,
//!   i16 advance, i16 page.
//!
//! A glyph is drawn at the pen plus its pre-space and moves the pen by its pre-space plus its
//! advance ([`Glyph::step`]). Measured on DS1's own subtitles in the talk font (part 1, 8:33: the
//! ten word edges of "...In thine exodus from the Undead Asylum, maketh pilgrimage to" fit this
//! within 1.4 px RMS, the advance alone 2.4 px; the ellipsis' dots stand 9 px apart at 1.2x, this
//! predicts 8.4 and the advance alone 6; with the advance alone the talk font's "i", pre-space 0
//! where its neighbours have 1, stood apart: "thi ne"). The menu font is taken to follow the same
//! rule, not measured (the recordings are 360p): its "." has the talk font's metrics (pre-space 2,
//! width 6, advance 5), and the rule changes only its punctuation and "g"/"q", whose cells then
//! end 2 px past the pen like every other letter's (3 with the advance alone).
//! Pages are the TPF's textures in name order (`DSFont24_0000`, `_0001`, `_1000`). The last page
//! holds the controller buttons, which the game's text writes as circled numbers (U+2460..).
use crate::dds::Image;
use crate::vfs::Vfs;
use crate::{fmt_err, Rd, Result};

pub const VERSION: u32 = 0x0001_0001;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// Cell on its page as texture coordinates (u0, v0, u1, v1).
    pub uv: [f32; 4],
    /// Pixels, at the font's own size.
    pub pre: f32,
    pub width: f32,
    pub advance: f32,
    pub height: f32,
    pub page: usize,
}

impl Glyph {
    /// How far it moves the pen, at the font's own size.
    pub fn step(&self) -> f32 {
        self.pre + self.advance
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ccm {
    /// Line height in pixels.
    pub line: f32,
    pub pages: usize,
    /// (first code, last code, first glyph index), sorted by code.
    groups: Vec<(u32, u32, usize)>,
    pub glyphs: Vec<Glyph>,
}

/// One glyph to draw: its texture page, screen rect (x0, y0, x1, y1) and texture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub page: usize,
    pub rect: [f32; 4],
    pub uv: [f32; 4],
}

impl Ccm {
    pub fn parse(d: &[u8]) -> Result<Ccm> {
        let r = Rd::new(d, false);
        if r.u32(0)? != VERSION {
            return fmt_err("not a Dark Souls CCM font");
        }
        let line = r.u16(8)? as f32;
        let (tw, th) = (r.u16(10)? as f32, r.u16(12)? as f32);
        let (ngroups, nglyphs) = (r.u16(16)? as usize, r.u16(18)? as usize);
        let (ogroups, oglyphs) = (r.u32(20)? as usize, r.u32(24)? as usize);
        let pages = r.u16(30)? as usize;
        if tw <= 0.0 || th <= 0.0 {
            return fmt_err("CCM: empty texture size");
        }
        let mut groups = Vec::with_capacity(ngroups);
        for i in 0..ngroups {
            let o = ogroups + i * 12;
            let (first, last, index) = (r.i32(o)?, r.i32(o + 4)?, r.i32(o + 8)?);
            if first < 0 || last < first || index < 0 || index as usize + (last - first) as usize >= nglyphs {
                return fmt_err(format!("CCM: bad code group {first}..{last} -> {index}"));
            }
            groups.push((first as u32, last as u32, index as usize));
        }
        groups.sort_unstable();
        let i16_at = |o: usize| -> Result<f32> { Ok(r.u16(o)? as i16 as f32) };
        let mut glyphs = Vec::with_capacity(nglyphs);
        for i in 0..nglyphs {
            let o = oglyphs + i * 24;
            let uv = [r.f32(o)?, r.f32(o + 4)?, r.f32(o + 8)?, r.f32(o + 12)?];
            let page = r.u16(o + 22)? as usize;
            if page >= pages.max(1) {
                return fmt_err(format!("CCM: glyph {i} on page {page} of {pages}"));
            }
            glyphs.push(Glyph { uv, pre: i16_at(o + 16)?, width: i16_at(o + 18)?, advance: i16_at(o + 20)?, height: ((uv[3] - uv[1]) * th).round(), page });
        }
        Ok(Ccm { line, pages, groups, glyphs })
    }

    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        let c = c as u32;
        let k = self.groups.partition_point(|g| g.1 < c);
        let &(first, last, index) = self.groups.get(k)?;
        (first <= c && c <= last).then(|| &self.glyphs[index + (c - first) as usize])
    }

    /// The glyph drawn for `c`: a missing character shows as "?".
    fn shown(&self, c: char) -> Option<&Glyph> {
        self.glyph(c).or_else(|| self.glyph('?'))
    }

    /// Height of the tallest cell (pixels at the font's own size): what a text line occupies.
    pub fn cell(&self) -> f32 {
        self.glyph('A').map_or(self.line, |g| g.height)
    }

    /// Width of `s` drawn at `scale`.
    pub fn measure(&self, s: &str, scale: f32) -> f32 {
        s.chars().filter(|&c| c != '\n').filter_map(|c| self.shown(c)).map(Glyph::step).sum::<f32>() * scale
    }

    /// Quads drawing `s` with its cells' top-left at (`x`, `y`). Pen positions are snapped to
    /// whole pixels so the letters keep their spacing at any scale.
    pub fn layout(&self, s: &str, x: f32, y: f32, scale: f32) -> Vec<Quad> {
        let mut pen = x;
        let mut out = Vec::new();
        for c in s.chars().filter(|&c| c != '\n') {
            let Some(g) = self.shown(c) else { continue };
            if g.width > 0.0 && c != ' ' {
                let x0 = (pen + g.pre * scale).round();
                let y0 = y.round();
                out.push(Quad { page: g.page, rect: [x0, y0, x0 + g.width * scale, y0 + g.height * scale], uv: g.uv });
            }
            pen += g.step() * scale;
        }
        out
    }

    /// `s` cut to fit `max_w`, ending with ".." when shortened.
    pub fn clip(&self, s: &str, max_w: f32, scale: f32) -> String {
        if self.measure(s, scale) <= max_w {
            return s.to_string();
        }
        let dots = self.measure("..", scale);
        let mut out = String::new();
        let mut w = 0.0;
        for c in s.chars() {
            let a = self.shown(c).map_or(0.0, |g| g.step() * scale);
            if w + a + dots > max_w {
                break;
            }
            w += a;
            out.push(c);
        }
        out.trim_end().to_string() + ".."
    }

    /// Word-wraps `s` to lines no wider than `max_w` (explicit newlines kept; a word wider than
    /// the line gets a line of its own).
    pub fn wrap(&self, s: &str, max_w: f32, scale: f32) -> Vec<String> {
        let mut out = Vec::new();
        for para in s.lines() {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if !line.is_empty() && self.measure(&candidate, scale) > max_w {
                    out.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = candidate;
                }
            }
            out.push(line);
        }
        out
    }
}

/// A font: its glyph table and texture pages.
pub struct Font {
    pub ccm: Ccm,
    pub pages: Vec<Image>,
}

impl Font {
    /// `/font/<lang>/<name>.ccm.dcx` and `.tpf.dcx`, e.g. ("English", "dsfont24").
    pub fn load(vfs: &Vfs, lang: &str, name: &str) -> Result<Font> {
        let read = |ext: &str| vfs.read(&format!("/font/{lang}/{name}.{ext}.dcx")).and_then(crate::dcx::maybe_decompress);
        let ccm = Ccm::parse(&read("ccm")?)?;
        let mut tex = crate::tpf::parse(&read("tpf")?)?;
        tex.sort_by(|a, b| a.name.cmp(&b.name));
        if tex.len() < ccm.pages {
            return fmt_err(format!("{name}: {} texture pages for {} in the CCM", tex.len(), ccm.pages));
        }
        let pages = tex.iter().take(ccm.pages).map(|t| crate::dds::decode(&t.dds)).collect::<Result<Vec<_>>>()?;
        Ok(Font { ccm, pages })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A CCM with codes 32..=34 (' ', '!', '"') and 63 ('?') on a 256x256 page.
    pub(crate) fn sample() -> Vec<u8> {
        let mut d = Vec::new();
        let groups: [(i32, i32, i32); 2] = [(32, 34, 0), (63, 63, 3)];
        let glyphs: [([f32; 4], [i16; 4]); 4] = [
            ([0.0, 0.0, 0.0, 0.1], [0, 3, 6, 0]),
            ([0.1, 0.0, 0.2, 0.1], [2, 7, 6, 0]),
            ([0.2, 0.0, 0.3, 0.1], [1, 9, 10, 0]),
            ([0.3, 0.0, 0.4, 0.1], [0, 12, 11, 0]),
        ];
        let (og, ogl) = (32u32, 32 + 12 * groups.len() as u32);
        for v in [VERSION, 0] {
            d.extend(v.to_le_bytes());
        }
        for v in [26u16, 256, 256, 32, groups.len() as u16, glyphs.len() as u16] {
            d.extend(v.to_le_bytes());
        }
        d.extend(og.to_le_bytes());
        d.extend(ogl.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        for (a, b, c) in groups {
            for v in [a, b, c] {
                d.extend(v.to_le_bytes());
            }
        }
        for (uv, m) in glyphs {
            for v in uv {
                d.extend(v.to_le_bytes());
            }
            for v in m {
                d.extend(v.to_le_bytes());
            }
        }
        let n = d.len() as u32;
        d[4..8].copy_from_slice(&n.to_le_bytes());
        d
    }

    #[test]
    fn glyphs_are_found_by_code_and_missing_ones_show_a_question_mark() {
        let c = Ccm::parse(&sample()).unwrap();
        assert_eq!((c.line, c.pages, c.glyphs.len()), (26.0, 1, 4));
        let bang = c.glyph('!').unwrap();
        assert_eq!((bang.pre, bang.width, bang.advance, bang.height), (2.0, 7.0, 6.0, 26.0));
        assert!(c.glyph('#').is_none() && c.glyph('\u{3042}').is_none());
        assert_eq!(c.measure("!\"", 1.0), 19.0, "pre-space and advance: 2 + 6, 1 + 10");
        assert_eq!(c.measure("#", 2.0), 22.0, "missing: drawn as '?'");
        assert_eq!(c.cell(), 26.0, "no 'A' in the sample: the line height");
    }

    #[test]
    fn layout_applies_pre_space_and_advance_and_skips_spaces() {
        let c = Ccm::parse(&sample()).unwrap();
        let q = c.layout("! \"", 10.0, 5.0, 2.0);
        assert_eq!(q.len(), 2, "the space draws nothing");
        assert_eq!(q[0].rect, [14.0, 5.0, 28.0, 57.0]);
        // '!' steps 16 (pre-space and advance), the space 12: '"' starts at 38 plus its
        // pre-space 2.
        assert_eq!(q[1].rect[0], 40.0);
        assert_eq!(q[1].uv, [0.2, 0.0, 0.3, 0.1]);
        assert!(Ccm::parse(&sample()[..20]).is_err());
        let mut bad = sample();
        bad[0] = 2;
        assert!(Ccm::parse(&bad).is_err(), "other CCM versions");
    }

    #[test]
    fn clipping_and_wrapping_measure_in_pixels() {
        let c = Ccm::parse(&sample()).unwrap();
        // "!" = 8, " " = 6, '"' = 11, "." is missing ('?', 11).
        assert_eq!(c.clip("!!!", 24.0, 1.0), "!!!");
        assert_eq!(c.clip("!!!", 23.0, 1.0), "..", "8 + 22 > 23");
        assert_eq!(c.clip("!!!!!!", 30.0, 1.0), "!..");
        assert_eq!(c.wrap("!! !! !!", 40.0, 1.0), ["!! !!", "!!"]);
        assert_eq!(c.wrap("!\n\"", 100.0, 1.0), ["!", "\""]);
        assert_eq!(c.wrap("!!!!!!!!", 10.0, 1.0), ["!!!!!!!!"], "a long word keeps its own line");
    }
}
