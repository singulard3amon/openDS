//! Path hashing and candidate-name generation. Archives only store hashes, so names
//! are recovered by hashing plausible paths (plus an optional user dictionary).

pub fn normalize(path: &str) -> String {
    let mut s = path.replace('\\', "/").to_lowercase();
    if !s.starts_with('/') {
        s.insert(0, '/');
    }
    s
}

pub fn hash(path: &str) -> u32 {
    normalize(path).bytes().fold(0u32, |h, c| h.wrapping_mul(37).wrapping_add(c as u32))
}

/// Derives candidate archive paths from the build-machine paths stored inside a container,
/// e.g. `...\INTERROOT_win32\obj\o3873\o3873.flver` suggests `/obj/o3873.objbnd.dcx`.
pub fn from_inner(inner: &str) -> Vec<String> {
    let s = inner.replace('\\', "/");
    let rel = match s.to_lowercase().find("interroot_win32/") {
        Some(i) => s[i + "interroot_win32/".len()..].to_string(),
        None => return Vec::new(),
    };
    let parts: Vec<&str> = rel.split('/').collect();
    let mut v = Vec::new();
    let dcx = |base: String, v: &mut Vec<String>| {
        v.push(base.clone());
        v.push(format!("{base}.dcx"));
    };
    match parts.as_slice() {
        ["obj", name, _] => dcx(format!("/obj/{name}.objbnd"), &mut v),
        ["chr", name, _] => {
            for ext in ["chrbnd", "anibnd", "texbnd", "behbnd"] {
                dcx(format!("/chr/{name}.{ext}"), &mut v);
            }
        }
        ["parts", name, _] => {
            dcx(format!("/parts/{name}.partsbnd"), &mut v);
            for suffix in ["_L", "_U", "_D"] {
                dcx(format!("/parts/{name}{suffix}.partsbnd"), &mut v);
            }
        }
        ["map", m, ..] => {
            let id = m.trim_start_matches('m');
            dcx(format!("/map/{m}/{m}.mapbnd"), &mut v);
            dcx(format!("/map/{m}/{m}.nvmbnd"), &mut v);
            dcx(format!("/map/{m}/h{id}.hkxbhd"), &mut v);
            dcx(format!("/map/{m}/l{id}.hkxbhd"), &mut v);
        }
        ["param", "DrawParam", f] => {
            let stem = f.split('_').next().unwrap_or("");
            dcx(format!("/param/DrawParam/{stem}_DrawParam.parambnd"), &mut v);
            dcx(format!("/param/DrawParam/{stem}.parambnd"), &mut v);
        }
        ["script", ..] => {
            for m in map_ids() {
                dcx(format!("/script/{m}.luabnd"), &mut v);
                dcx(format!("/script/talk/{m}.talkesdbnd"), &mut v);
            }
        }
        _ => {}
    }
    v
}

/// All map ids `mAA_BB_00_00` known to exist in DS1 (areas 10-18, up to 3 sub-areas each).
pub fn map_ids() -> Vec<String> {
    let mut v = Vec::new();
    for a in 10..19 {
        for b in 0..4 {
            v.push(format!("m{a:02}_{b:02}_00_00"));
        }
    }
    v
}

/// Generates plausible DS1 paths. Not exhaustive; unmatched files stay addressable by hash.
pub fn candidates() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let fixed = [
        "/param/GameParam/GameParam.parambnd",
        "/param/DrawParam/DrawParam.parambnd",
        "/param/GameParam/GameParam.parambnd.dcx",
        "/param/GameParam/GameParam.parambnd.dcx",
        "/paramdef/paramdef.paramdefbnd",
        "/paramdef/paramdef.paramdefbnd.dcx",
        "/mtd/Mtd.mtdbnd",
        "/mtd/Mtd.mtdbnd.dcx",
        "/event/common.emevd",
        "/event/common.emevd.dcx",
        "/menu/menu.tpf",
        "/other/SYSTEM.dat",
    ];
    v.extend(fixed.iter().map(|s| s.to_string()));
    for m in map_ids() {
        for ext in ["emevd", "emevd.dcx"] {
            v.push(format!("/event/{m}.{ext}"));
        }
    }
    for c in 0..10000 {
        v.push(format!("/obj/o{c:04}.objbnd"));
        v.push(format!("/obj/o{c:04}.objbnd.dcx"));
    }

    for lang in ["ENGLISH", "FRENCH", "GERMAN", "ITALIAN", "JAPANESE", "KOREAN", "POLISH", "RUSSIAN", "SPANISH", "TCHINESE"] {
        for n in ["menu", "item", "news", "ngword"] {
            v.push(format!("/msg/{lang}/{n}.msgbnd"));
            v.push(format!("/msg/{lang}/{n}.msgbnd.dcx"));
        }
    }
    for c in 0..10000 {
        for ext in ["chrbnd", "anibnd", "chrbnd.dcx", "anibnd.dcx", "chrtpfbdt", "chrtpfbhd", "texbnd", "behbnd", "behbnd.dcx"] {
            v.push(format!("/chr/c{c:04}.{ext}"));
        }
    }
    // Player animation archives: common (a00 lo/md/hi) and per weapon-motion group (a0x..a9x).
    for s in ["a00_lo", "a00_md", "a00_hi", "a0x", "a1x", "a2x", "a3x", "a4x", "a5x", "a6x", "a7x", "a8x", "a9x"] {
        v.push(format!("/chr/c0000_{s}.anibnd.dcx"));
    }
    for a in 10..20 {
        for b in 0..4 {
            let m = format!("m{a:02}_{b:02}_00_00");
            for ext in ["msb", "msb.dcx"] {
                v.push(format!("/map/MapStudio/{m}.{ext}"));
            }
            for ext in ["mtd", "tpfbhd", "tpfbdt", "flver", "mapbnd", "hkx", "nvm", "btl", "mcp", "mcg", "emevd", "ems", "esd", "mapbhd", "mapbdt", "lua"] {
                v.push(format!("/map/{m}/{m}.{ext}"));
                v.push(format!("/map/{m}/{m}.{ext}.dcx"));
            }
            for ext in ["hkxbhd", "hkxbdt", "breakobj", "tpfbhd", "tpfbdt", "mapbhd", "mapbdt", "nvmbnd", "mcp", "mcg"] {
                v.push(format!("/map/{m}/{m}.{ext}"));
            }
            for i in 0..200 {
                v.push(format!("/map/{m}/{m}_{i:04}.flver"));
            }
        }
        v.push(format!("/map/m{a:02}/m{a:02}.mapbnd"));
    }
    for c in 0..1000 {
        for ext in ["tpf", "tpf.dcx", "bnd", "bnd.dcx"] {
            v.push(format!("/parts/{c}.{ext}"));
            v.push(format!("/facegen/{c}.{ext}"));
        }
    }
    v.push("/map/MapViewList.loadlistlist".into());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_case_and_slash_insensitive() {
        assert_eq!(hash("\\Chr\\C1000.chrbnd"), hash("/chr/c1000.chrbnd"));
        assert_eq!(hash("chr/c1000.chrbnd"), hash("/chr/c1000.chrbnd"));
    }

    #[test]
    fn hash_known_vector() {
        // "/a" => ('/'=47)*37 + 'a'(97)
        assert_eq!(hash("/a"), 47 * 37 + 97);
    }
}
