//! DRB: FromSoftware's menu and HUD layout file (`/menu/menu.drb.dcx`). Every menu, the HUD,
//! banners and prompts are dialogs of shapes on a 1280x720 screen, drawn from the menu TPFs.
//!
//! File: "DRB\0" and 12 zero bytes, then chunks: a 4-byte tag, u32 size, u32 count, u32 0, then
//! `size` bytes. Chunks: STR (UTF-16 strings, referenced by byte offset), TEXI (16 bytes per
//! texture: name, path), SHPR (shape data), CTPR (control data), ANIP, INTP, SCDP, SHAP (8 bytes
//! per shape: type name, offset in SHPR), CTRL (likewise for controls), ANIK, ANIO, ANIM, SCDK,
//! SCDO, SCDL, DLGO (32 bytes per element: name, SHAP offset, CTRL offset, ...), DLG (64 bytes per
//! dialog: name, its own SHAP and CTRL offsets, ..., at +32 its element count and DLGO offset),
//! END.
//!
//! Shapes all start with their rect (i16 left, top, right, bottom), relative to the dialog
//! they are in. Then, by type:
//! - Sprite: i16 texel rect (u0, v0, u1, v1), i16 TEXI index (-1: filled in at run time, e.g.
//!   an item icon), u16 flags (0x200 additive), 4 bytes, u32 colour;
//! - Dialog: i16 index of the dialog placed at the rect;
//! - MonoRect: 8 bytes, u32 colour;
//! - Text: i32, i32 alignment, u32 colour, i32 font, i32 size, i32 length;
//! - GouraudRect: 4 bytes, u32 colours top-left, top-right, bottom-left, bottom-right.
//!
//! Colours are u32 0xRRGGBBAA (menu text is 0xCAB99CFF, DS1's beige).
use crate::{fmt_err, Rd, Result};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Null,
    Dialog { dialog: usize },
    /// `orient`: flag bits 4.. — 1 turns the texel rect 90 degrees clockwise, 2 turns it 180
    /// degrees, 4 flips it up-down, 8 flips it left-right (the parchment's right strip and the
    /// frame bars are stored turned; the left arrows and the left-hand icon are flipped).
    Sprite { uv: [f32; 4], tex: Option<usize>, additive: bool, orient: u8, color: [f32; 4] },
    MonoRect { color: [f32; 4] },
    Text { align: u32, color: [f32; 4], font: u32, size: u32 },
    /// GouraudRect: corner colours top-left, top-right, bottom-left, bottom-right.
    Gradient { colors: [[f32; 4]; 4] },
    /// ScrollText, MonoFrame, GouraudSprite, Mask.
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Elem {
    pub name: String,
    pub rect: [f32; 4],
    pub shape: Shape,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub name: String,
    pub elems: Vec<Elem>,
}

/// An element placed on screen (1280x720 coordinates) by [`Drb::flatten`].
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<'a> {
    /// Element names from the flattened dialog down, joined by '/' ("F20-00_item/icon").
    pub path: String,
    pub rect: [f32; 4],
    pub shape: &'a Shape,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drb {
    /// TEXI texture names ("Menu08"), by index.
    pub textures: Vec<String>,
    pub dialogs: Vec<Dialog>,
    by_name: HashMap<String, usize>,
}

/// `v` as 0xRRGGBBAA.
pub fn color(v: u32) -> [f32; 4] {
    [(v >> 24) as f32 / 255.0, (v >> 16 & 255) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]
}

impl Drb {
    pub fn parse(d: &[u8]) -> Result<Drb> {
        if d.len() < 16 || &d[..4] != b"DRB\0" {
            return fmt_err("not a DRB file");
        }
        let r = Rd::new(d, false);
        let mut chunks: HashMap<String, (usize, usize, usize)> = HashMap::new();
        let mut o = 16;
        while o + 16 <= d.len() {
            let tag = String::from_utf8_lossy(&d[o..o + 4]).trim_end_matches('\0').to_string();
            let (size, count) = (r.u32(o + 4)? as usize, r.u32(o + 8)? as usize);
            if tag == "END" {
                break;
            }
            if o + 16 + size > d.len() {
                return fmt_err(format!("DRB: chunk {tag} runs past the end"));
            }
            chunks.insert(tag, (o + 16, size, count));
            o += 16 + size;
        }
        let chunk = |t: &str| chunks.get(t).copied().ok_or_else(|| crate::Error::Format(format!("DRB: no {t} chunk")));
        let (strs, str_len, _) = chunk("STR")?;
        let string = |off: u32| -> Result<String> {
            let mut units = Vec::new();
            let mut p = strs + off as usize;
            while p + 2 <= strs + str_len {
                let u = r.u16(p)?;
                if u == 0 {
                    break;
                }
                units.push(u);
                p += 2;
            }
            Ok(String::from_utf16_lossy(&units))
        };
        let (texi, _, ntex) = chunk("TEXI")?;
        let textures = (0..ntex).map(|i| string(r.u32(texi + i * 16)?)).collect::<Result<Vec<_>>>()?;
        let (shap, shap_len, _) = chunk("SHAP")?;
        let (shpr, shpr_len, _) = chunk("SHPR")?;
        let (dlgo, dlgo_len, _) = chunk("DLGO")?;
        let (dlg, _, ndlg) = chunk("DLG")?;
        let shape = |off: u32| -> Result<([f32; 4], Shape)> {
            let off = off as usize;
            if off + 8 > shap_len {
                return fmt_err("DRB: shape offset out of range");
            }
            let kind = string(r.u32(shap + off)?)?;
            let s = shpr + r.u32(shap + off + 4)? as usize;
            if s + 8 > shpr + shpr_len {
                return fmt_err("DRB: shape data out of range");
            }
            let i16_at = |p: usize| -> Result<f32> { Ok(r.u16(p)? as i16 as f32) };
            let rect = [i16_at(s)?, i16_at(s + 2)?, i16_at(s + 4)?, i16_at(s + 6)?];
            let shape = match kind.as_str() {
                "Null" => Shape::Null,
                "Dialog" => {
                    let i = r.u16(s + 8)? as i16;
                    if i < 0 || i as usize >= ndlg {
                        Shape::Null
                    } else {
                        Shape::Dialog { dialog: i as usize }
                    }
                }
                "Sprite" => {
                    let tex = r.u16(s + 16)? as i16;
                    Shape::Sprite {
                        uv: [i16_at(s + 8)?, i16_at(s + 10)?, i16_at(s + 12)?, i16_at(s + 14)?],
                        tex: (tex >= 0 && (tex as usize) < textures.len()).then_some(tex as usize),
                        additive: r.u16(s + 18)? & 0x200 != 0,
                        orient: (r.u16(s + 18)? >> 4 & 0xF) as u8,
                        color: color(r.u32(s + 24)?),
                    }
                }
                "MonoRect" => Shape::MonoRect { color: color(r.u32(s + 16)?) },
                "GouraudRect" => Shape::Gradient { colors: [color(r.u32(s + 12)?), color(r.u32(s + 16)?), color(r.u32(s + 20)?), color(r.u32(s + 24)?)] },
                "Text" => Shape::Text { align: r.u32(s + 12)?, color: color(r.u32(s + 16)?), font: r.u32(s + 20)?, size: r.u32(s + 24)? },
                _ => Shape::Other(kind),
            };
            Ok((rect, shape))
        };
        let mut dialogs = Vec::with_capacity(ndlg);
        for i in 0..ndlg {
            let e = dlg + i * 64;
            let (n, first) = (r.u32(e + 32)? as usize, r.u32(e + 36)? as usize);
            if first + n * 32 > dlgo_len {
                return fmt_err(format!("DRB: dialog {i} elements out of range"));
            }
            let elems = (0..n)
                .map(|k| {
                    let o = dlgo + first + k * 32;
                    let (rect, shape) = shape(r.u32(o + 4)?)?;
                    Ok(Elem { name: string(r.u32(o)?)?, rect, shape })
                })
                .collect::<Result<Vec<_>>>()?;
            dialogs.push(Dialog { name: string(r.u32(e)?)?, elems });
        }
        let by_name = dialogs.iter().enumerate().rev().map(|(i, d)| (d.name.clone(), i)).collect();
        Ok(Drb { textures, dialogs, by_name })
    }

    pub fn load(vfs: &crate::vfs::Vfs) -> Result<Drb> {
        Self::parse(&crate::dcx::maybe_decompress(vfs.read("/menu/menu.drb.dcx")?)?)
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// Every element of dialog `i` and its sub-dialogs, in drawing order, with screen rects
    /// (the dialog's own origin at `origin`).
    pub fn flatten(&self, i: usize, origin: [f32; 2]) -> Vec<Placed<'_>> {
        let mut out = Vec::new();
        self.walk(i, origin, "", 0, &mut out);
        out
    }

    fn walk<'a>(&'a self, i: usize, at: [f32; 2], prefix: &str, depth: usize, out: &mut Vec<Placed<'a>>) {
        let Some(d) = self.dialogs.get(i) else { return };
        if depth > 16 {
            return;
        }
        for e in &d.elems {
            let rect = [e.rect[0] + at[0], e.rect[1] + at[1], e.rect[2] + at[0], e.rect[3] + at[1]];
            let path = if prefix.is_empty() { e.name.clone() } else { format!("{prefix}/{}", e.name) };
            out.push(Placed { path: path.clone(), rect, shape: &e.shape });
            if let Shape::Dialog { dialog } = e.shape {
                self.walk(dialog, [rect[0], rect[1]], &path, depth + 1, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DRB with dialogs "Root" (a sprite and dialog "Child" at (10, 20)) and "Child" (a
    /// MonoRect).
    fn sample() -> Vec<u8> {
        let mut strs: Vec<u8> = Vec::new();
        let mut put = |s: &str| {
            let o = strs.len() as u32;
            for u in s.encode_utf16().chain([0]) {
                strs.extend(u.to_le_bytes());
            }
            o
        };
        let (s_root, s_child, s_spr, s_dlg, s_mono, s_tex, s_a, s_b, s_c) = (put("Root"), put("Child"), put("Sprite"), put("Dialog"), put("MonoRect"), put("Menu08"), put("bar"), put("sub"), put("box"));
        let mut shpr: Vec<u8> = Vec::new();
        let i16s = |v: &mut Vec<u8>, xs: &[i16]| xs.iter().for_each(|x| v.extend(x.to_le_bytes()));
        // Sprite at 0, Dialog at 28, MonoRect at 52.
        i16s(&mut shpr, &[1, 2, 101, 12, 3, 244, 69, 256, 0, 0x100, 0, 0]);
        shpr.extend(0xFF80_00FFu32.to_le_bytes());
        i16s(&mut shpr, &[10, 20, 50, 60, 1, 0x100, 0, 0, -1, -1, 0, 0]);
        i16s(&mut shpr, &[0, 0, 5, 5, 1, 0, 0, 0]);
        shpr.extend(0x0A0A_0AFFu32.to_le_bytes());
        let mut shap = Vec::new();
        for (t, o) in [(s_spr, 0u32), (s_dlg, 28), (s_mono, 52), (s_dlg, 28)] {
            shap.extend(t.to_le_bytes());
            shap.extend(o.to_le_bytes());
        }
        let mut dlgo = Vec::new();
        for (n, sh) in [(s_a, 0u32), (s_b, 8), (s_c, 16)] {
            dlgo.extend(n.to_le_bytes());
            dlgo.extend(sh.to_le_bytes());
            dlgo.extend([0u8; 24]);
        }
        let mut dlg = Vec::new();
        for (n, count, first) in [(s_root, 2u32, 0u32), (s_child, 1, 64)] {
            let mut e = [0u8; 64];
            e[..4].copy_from_slice(&n.to_le_bytes());
            e[4..8].copy_from_slice(&24u32.to_le_bytes());
            e[32..36].copy_from_slice(&count.to_le_bytes());
            e[36..40].copy_from_slice(&first.to_le_bytes());
            dlg.extend(e);
        }
        let mut texi = Vec::new();
        texi.extend(s_tex.to_le_bytes());
        texi.extend([0u8; 12]);
        let mut d = b"DRB\0".to_vec();
        d.extend([0u8; 12]);
        for (tag, body, count) in [(b"STR\0", &strs, 9), (b"TEXI", &texi, 1), (b"SHPR", &shpr, 1), (b"SHAP", &shap, 4), (b"DLGO", &dlgo, 3), (b"DLG\0", &dlg, 2)] {
            d.extend(tag);
            d.extend((body.len() as u32).to_le_bytes());
            d.extend((count as u32).to_le_bytes());
            d.extend([0u8; 4]);
            d.extend(body.iter());
        }
        d.extend(b"END\0");
        d.extend([0u8; 12]);
        d
    }

    #[test]
    fn dialogs_shapes_and_flattening() {
        let drb = Drb::parse(&sample()).unwrap();
        assert_eq!(drb.textures, ["Menu08"]);
        let root = drb.find("Root").unwrap();
        let d = &drb.dialogs[root];
        assert_eq!(d.elems.len(), 2);
        assert_eq!(d.elems[0].rect, [1.0, 2.0, 101.0, 12.0]);
        match &d.elems[0].shape {
            Shape::Sprite { uv, tex, additive, orient, color } => {
                assert_eq!((*uv, *tex, *additive, *orient), ([3.0, 244.0, 69.0, 256.0], Some(0), false, 0));
                assert_eq!(*color, [1.0, 128.0 / 255.0, 0.0, 1.0]);
            }
            s => panic!("{s:?}"),
        }
        let flat = drb.flatten(root, [100.0, 0.0]);
        let paths: Vec<&str> = flat.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["bar", "sub", "sub/box"]);
        assert_eq!(flat[2].rect, [110.0, 20.0, 115.0, 25.0], "inside the child dialog's origin");
        assert!(matches!(flat[2].shape, Shape::MonoRect { color } if color[3] == 1.0 && color[0] < 0.05));
        assert!(Drb::parse(b"DRX\0").is_err());
    }
}
