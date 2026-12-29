//! DS1 menu item icons. Params give each item an icon id (`iconId`; armour has `iconIdM` and
//! `iconIdF`). The icons sit in TPF sheets named `Icon{id / 1000}{(id % 1000) / 132}`
//! (in `/menu/menu_0` and `/menu/menu_4`), as 82x92 cells, 12 per row, 132 per sheet.
use crate::dds::{self, Image};
use crate::gameparam::GameParams;
use crate::inventory::ItemKind;
use crate::vfs::Vfs;
use std::collections::HashMap;

pub const CELL_W: usize = 82;
pub const CELL_H: usize = 92;
const PER_ROW: i64 = 12;
const PER_SHEET: i64 = 132;
/// Menu texture packs holding the icon sheets.
pub const ARCHIVES: [&str; 2] = ["/menu/menu_0.tpf.dcx", "/menu/menu_4.tpf.dcx"];

/// The menu's texture packs in load order: `/menu/menu_0..7`, then the language's
/// `menu_local`, whose textures replace the base packs' of the same name. The base `Title`
/// is the console edition's ("with ARTORIAS OF THE ABYSS EDITION"); the English local one is
/// the PC's "PREPARE TO DIE(TM) EDITION", and its `Menu14` (YOU DIED and the other banners,
/// the copyright strip), `Menu15`, `Menu20`, `Menu21` (area names, Japanese in the base) and
/// `Menu30` are the localized ones.
pub fn menu_packs() -> Vec<String> {
    let mut v: Vec<String> = (0..8).map(|i| format!("/menu/menu_{i}.tpf.dcx")).collect();
    v.push("/menu/ENGLISH/menu_local.tpf.dcx".into());
    v
}

/// The menu textures (DDS) by name, `keep` choosing which, with the later packs of
/// [`menu_packs`] winning.
pub fn menu_textures(vfs: &Vfs, keep: impl Fn(&str) -> bool) -> HashMap<String, Vec<u8>> {
    let mut out = HashMap::new();
    for p in menu_packs() {
        let Ok(raw) = vfs.read(&p) else { continue };
        let Ok(tex) = crate::dcx::maybe_decompress(raw).and_then(|d| crate::tpf::parse(&d)) else { continue };
        out.extend(tex.into_iter().filter(|t| keep(&t.name)).map(|t| (t.name, t.dds)));
    }
    out
}
/// Decoded sheets kept at once (each is up to 4 MB).
const SHEETS_KEPT: usize = 2;

/// Sheet name and top-left pixel of icon `icon`'s cell.
pub fn cell(icon: i64) -> Option<(String, usize, usize)> {
    if icon < 0 {
        return None;
    }
    let k = icon % 1000;
    let n = k % PER_SHEET;
    Some((format!("Icon{}{}", icon / 1000, k / PER_SHEET), (n % PER_ROW) as usize * CELL_W, (n / PER_ROW) as usize * CELL_H))
}

/// Icon id of item `id` of `kind` (upgraded and infused items share their base's icon).
pub fn icon_id(gp: &GameParams, kind: ItemKind, id: i64, female: bool) -> Option<i64> {
    let row = gp.resolve(kind.table(), id)?;
    let field = match kind {
        ItemKind::Protector if female => "iconIdF",
        ItemKind::Protector => "iconIdM",
        _ => "iconId",
    };
    gp.int(kind.table(), row, field).filter(|&i| i >= 0)
}

/// Icon sheets read on demand. Cropped icons are cached; with `half` they are halved
/// (41x46), which also gives the low-res PS1 look.
pub struct Icons {
    dds: HashMap<String, Vec<u8>>,
    sheets: HashMap<String, Image>,
    cache: HashMap<i64, Option<Image>>,
    half: bool,
}

impl Icons {
    /// Reads the icon sheets' (still compressed) DDS data; missing packs leave icons absent.
    pub fn load(vfs: &Vfs, half: bool) -> Icons {
        let mut dds = HashMap::new();
        for a in ARCHIVES {
            let Ok(raw) = vfs.read(a) else { continue };
            let Ok(d) = crate::dcx::maybe_decompress(raw) else { continue };
            let Ok(texs) = crate::tpf::parse(&d) else { continue };
            dds.extend(texs.into_iter().filter(|t| t.name.starts_with("Icon")).map(|t| (t.name, t.dds)));
        }
        Icons { dds, sheets: HashMap::new(), cache: HashMap::new(), half }
    }

    /// Number of icon sheets found.
    pub fn sheet_count(&self) -> usize {
        self.dds.len()
    }

    /// The icon `icon` as RGBA, or `None` when its sheet is missing.
    pub fn get(&mut self, icon: i64) -> Option<&Image> {
        if !self.cache.contains_key(&icon) {
            let img = self.crop(icon);
            self.cache.insert(icon, img);
        }
        self.cache.get(&icon).and_then(Option::as_ref)
    }

    fn crop(&mut self, icon: i64) -> Option<Image> {
        let (sheet, x0, y0) = cell(icon)?;
        if !self.sheets.contains_key(&sheet) {
            let img = dds::decode(self.dds.get(&sheet)?).ok()?;
            if self.sheets.len() >= SHEETS_KEPT {
                self.sheets.clear();
            }
            self.sheets.insert(sheet.clone(), img);
        }
        let s = &self.sheets[&sheet];
        if x0 + CELL_W > s.w || y0 + CELL_H > s.h {
            return None;
        }
        let mut rgba = Vec::with_capacity(CELL_W * CELL_H * 4);
        for y in y0..y0 + CELL_H {
            rgba.extend_from_slice(&s.rgba[(y * s.w + x0) * 4..(y * s.w + x0 + CELL_W) * 4]);
        }
        let img = Image { w: CELL_W, h: CELL_H, rgba };
        Some(if self.half { dds::downscale(img, CELL_H / 2) } else { img })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_ids_map_to_sheet_cells() {
        assert_eq!(cell(7), Some(("Icon00".into(), 7 * 82, 0)));
        assert_eq!(cell(121), Some(("Icon00".into(), 1 * 82, 10 * 92)));
        assert_eq!(cell(2005), Some(("Icon20".into(), 5 * 82, 0)));
        assert_eq!(cell(1161), Some(("Icon11".into(), 5 * 82, 2 * 92)));
        assert_eq!(cell(4043), Some(("Icon40".into(), 7 * 82, 3 * 92)));
        assert_eq!(cell(-1), None);
    }
}
