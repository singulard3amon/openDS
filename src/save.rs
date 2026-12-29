//! Save games: the hero's state and the event flags (boss kills, opened doors and shortcuts,
//! picked-up treasures all live in flags), in a small line-based text file:
//!
//! ```text
//! opends-save 1
//! map m10_02_00_00
//! pos -24 -33.7 10.6
//! flag 11010000 1
//! item goods 2010 1
//! ```
//!
//! One `key values...` per line. Unknown keys are skipped, so a newer save still loads its
//! known parts. Written atomically: a temporary file renamed over the old one.
use crate::game::Home;
use crate::inventory::{Item, ItemKind};
use crate::progress::{Bloodstain, Progress};
use crate::{Error, Result};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub const MAGIC: &str = "opends-save";
pub const VERSION: u32 = 1;

/// Everything a save restores. `pos`/`facing` is where the hero stood (alive, on the ground).
#[derive(Debug, Clone, PartialEq)]
pub struct Save {
    /// Starting class (CharaInitParam row): the body (sex, face).
    pub class: i32,
    pub map: String,
    pub pos: [f32; 3],
    pub facing: f32,
    /// Camera yaw and pitch.
    pub cam: (f32, f32),
    pub hp: f32,
    pub estus: u32,
    /// Flask size: 0 before Oscar hands the Estus Flask over (saves without it: the full 5).
    pub estus_max: u32,
    pub deaths: u32,
    /// The bonfire rested at last.
    pub home: Option<Home>,
    pub progress: Progress,
    pub inventory: Vec<Item>,
    pub equipment: [i64; crate::equip::SLOTS],
    /// The usable-item slots' goods ids (-1 empty), and the one in use.
    pub items: [i64; crate::equip::ITEM_SLOTS],
    pub quick: i64,
    /// Arrows and bolts (weapon ids, -1 empty).
    pub ammo: [i64; crate::equip::AMMO_SLOTS],
    /// Read from a save older than the five usable-item slots: the game fills the free slots
    /// from the goods carried once loaded (not written back).
    pub fill_items: bool,
    /// Attuned spells (goods ids, -1 empty), the one in the HUD's slot and the casts left.
    /// `None` from saves before spells: the class's own, full.
    pub spells: Option<([i64; crate::equip::SPELL_SLOTS], usize, [u32; crate::equip::SPELL_SLOTS])>,
    /// Event and talk flags, sorted by id.
    pub flags: Vec<(i64, bool)>,
    /// Total time played, in seconds.
    pub playtime: f64,
}

impl Default for Save {
    fn default() -> Save {
        Save {
            class: 3000,
            map: String::new(),
            pos: [0.0; 3],
            facing: 0.0,
            cam: (0.0, 0.0),
            hp: 1.0,
            estus: 0,
            estus_max: crate::actor::ESTUS_MAX,
            deaths: 0,
            home: None,
            progress: Progress::default(),
            inventory: Vec::new(),
            equipment: crate::equip::BARE,
            items: crate::equip::Equipment::default().items,
            quick: crate::equip::ESTUS,
            ammo: [-1; crate::equip::AMMO_SLOTS],
            fill_items: false,
            spells: None,
            flags: Vec::new(),
            playtime: 0.0,
        }
    }
}

fn kind_name(k: ItemKind) -> &'static str {
    match k {
        ItemKind::Weapon => "weapon",
        ItemKind::Protector => "protector",
        ItemKind::Accessory => "accessory",
        ItemKind::Goods => "goods",
    }
}

fn kind_from(s: &str) -> Option<ItemKind> {
    Some(match s {
        "weapon" => ItemKind::Weapon,
        "protector" => ItemKind::Protector,
        "accessory" => ItemKind::Accessory,
        "goods" => ItemKind::Goods,
        _ => return None,
    })
}

/// `{}` prints the shortest text that parses back to the same f32.
fn floats(v: &[f32]) -> String {
    v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
}

impl Save {
    pub fn to_text(&self) -> String {
        let mut s = format!("{MAGIC} {VERSION}\n");
        let p = &self.progress;
        let _ = writeln!(s, "class {}", self.class);
        if !p.name.is_empty() {
            let _ = writeln!(s, "name {}", p.name);
        }
        let _ = writeln!(s, "map {}", self.map);
        let _ = writeln!(s, "pos {}", floats(&self.pos));
        let _ = writeln!(s, "facing {}", self.facing);
        let _ = writeln!(s, "cam {}", floats(&[self.cam.0, self.cam.1]));
        let _ = writeln!(s, "hp {}", self.hp);
        let _ = writeln!(s, "estus {}", self.estus);
        let _ = writeln!(s, "estus_max {}", self.estus_max);
        let _ = writeln!(s, "deaths {}", self.deaths);
        let _ = writeln!(s, "playtime {}", self.playtime.round() as u64);
        if let Some(h) = &self.home {
            let _ = writeln!(s, "home {} {} {}", h.map, floats(&h.pos), h.facing);
        }
        let _ = writeln!(s, "attrs {}", p.attrs.map(|a| a.to_string()).join(" "));
        let _ = writeln!(s, "level {}", p.level);
        let _ = writeln!(s, "souls {}", p.souls);
        let _ = writeln!(s, "humanity {}", p.humanity);
        if p.human {
            let _ = writeln!(s, "human 1");
        }
        if let Some(b) = &p.bloodstain {
            let _ = writeln!(s, "bloodstain {} {} {}", floats(&b.pos), b.souls, b.humanity);
        }
        for (flag, level) in &p.kindled {
            let _ = writeln!(s, "kindled {flag} {level}");
        }
        if p.locked_gestures != 0 {
            let _ = writeln!(s, "gestures_locked {}", p.locked_gestures);
        }
        if p.estus_level > 0 {
            let _ = writeln!(s, "flask {}", p.estus_level);
        }
        for (row, n) in p.bought.iter().filter(|b| b.1 > 0) {
            let _ = writeln!(s, "bought {row} {n}");
        }
        let _ = writeln!(s, "equipment {}", self.equipment.map(|i| i.to_string()).join(" "));
        let _ = writeln!(s, "items {}", self.items.map(|i| i.to_string()).join(" "));
        let _ = writeln!(s, "quick {}", self.quick);
        let _ = writeln!(s, "ammo {}", self.ammo.map(|i| i.to_string()).join(" "));
        if let Some((ids, k, casts)) = &self.spells {
            let _ = writeln!(s, "spells {} {}", k, ids.map(|i| i.to_string()).join(" "));
            let _ = writeln!(s, "casts {}", casts.map(|i| i.to_string()).join(" "));
        }
        for it in &self.inventory {
            let _ = writeln!(s, "item {} {} {}", kind_name(it.kind), it.id, it.num);
        }
        for &(id, on) in &self.flags {
            let _ = writeln!(s, "flag {id} {}", on as u8);
        }
        s
    }

    pub fn parse(text: &str) -> Result<Save> {
        let mut lines = text.lines().enumerate();
        let header: Vec<&str> = lines.next().map(|(_, l)| l.split_whitespace().collect()).unwrap_or_default();
        if header.first() != Some(&MAGIC) {
            return Err(Error::Format("not an openDS save".into()));
        }
        match header.get(1).and_then(|v| v.parse::<u32>().ok()) {
            Some(v) if v <= VERSION => {}
            v => return Err(Error::Format(format!("save version {v:?}; this build reads up to {VERSION}"))),
        }
        let mut s = Save::default();
        let (mut has_map, mut has_pos, mut has_items) = (false, false, false);
        for (n, line) in lines {
            let w: Vec<&str> = line.split_whitespace().collect();
            let Some((&key, v)) = w.split_first() else { continue };
            let bad = || Error::Format(format!("save line {}: {line:?}", n + 1));
            let f = |i: usize| v.get(i).and_then(|x| x.parse::<f32>().ok()).ok_or_else(bad);
            let i = |k: usize| v.get(k).and_then(|x| x.parse::<i64>().ok()).ok_or_else(bad);
            match key {
                "class" => s.class = i(0)? as i32,
                // The rest of the line, spaces and all.
                "name" => s.progress.name = line.trim().strip_prefix("name").unwrap_or("").trim().to_string(),
                "map" => {
                    s.map = v.first().ok_or_else(bad)?.to_string();
                    has_map = true;
                }
                "pos" => {
                    s.pos = [f(0)?, f(1)?, f(2)?];
                    has_pos = true;
                }
                "facing" => s.facing = f(0)?,
                "cam" => s.cam = (f(0)?, f(1)?),
                "hp" => s.hp = f(0)?,
                "estus" => s.estus = i(0)? as u32,
                "estus_max" => s.estus_max = i(0)? as u32,
                "deaths" => s.deaths = i(0)? as u32,
                "playtime" => s.playtime = i(0)? as f64,
                "home" => s.home = Some(Home { map: v.first().ok_or_else(bad)?.to_string(), pos: [f(1)?, f(2)?, f(3)?], facing: f(4)? }),
                "attrs" => {
                    for (k, a) in s.progress.attrs.iter_mut().enumerate() {
                        *a = i(k)?;
                    }
                }
                "level" => s.progress.level = i(0)?,
                "souls" => s.progress.souls = i(0)?,
                "humanity" => s.progress.humanity = i(0)?,
                "human" => s.progress.human = i(0)? != 0,
                "bloodstain" => s.progress.bloodstain = Some(Bloodstain { pos: [f(0)?, f(1)?, f(2)?], souls: i(3)?, humanity: i(4)? }),
                "kindled" => s.progress.kindled.push((i(0)?, i(1)?)),
                "bought" => s.progress.bought.push((i(0)?, i(1)?)),
                "flask" => s.progress.estus_level = i(0)?.clamp(0, crate::progress::ESTUS_LEVEL_MAX),
                "gestures_locked" => s.progress.locked_gestures = i(0)? as u16 & 0x7fff,
                "equipment" => {
                    // Saves from before the second weapon slots have 8 ids; those stay empty.
                    for (k, e) in s.equipment.iter_mut().enumerate() {
                        match i(k) {
                            Ok(x) => *e = x,
                            Err(_) if k >= crate::equip::WORN => break,
                            Err(err) => return Err(err),
                        }
                    }
                }
                "quick" => s.quick = i(0)?,
                "items" => {
                    has_items = true;
                    for (k, e) in s.items.iter_mut().enumerate() {
                        *e = i(k)?;
                    }
                }
                "ammo" => {
                    for (k, e) in s.ammo.iter_mut().enumerate() {
                        *e = i(k)?;
                    }
                }
                "spells" => {
                    // Older saves wrote 10 entries: the rest are empty.
                    let mut ids = [-1; crate::equip::SPELL_SLOTS];
                    for (k, e) in ids.iter_mut().enumerate().take(v.len().saturating_sub(1)) {
                        *e = i(k + 1)?;
                    }
                    let casts = s.spells.map(|x| x.2).unwrap_or_default();
                    s.spells = Some((ids, (i(0)? as usize).min(crate::equip::SPELL_SLOTS - 1), casts));
                }
                "casts" => {
                    let mut casts = [0; crate::equip::SPELL_SLOTS];
                    for (k, e) in casts.iter_mut().enumerate().take(v.len()) {
                        *e = i(k)? as u32;
                    }
                    let (ids, k, _) = s.spells.unwrap_or(([-1; crate::equip::SPELL_SLOTS], 0, casts));
                    s.spells = Some((ids, k, casts));
                }
                "item" => {
                    let kind = v.first().and_then(|k| kind_from(k)).ok_or_else(bad)?;
                    s.inventory.push(Item { kind, id: i(1)?, num: i(2)? as u32 });
                }
                "flag" => s.flags.push((i(0)?, i(1)? != 0)),
                _ => {}
            }
        }
        if !has_map || !has_pos {
            return Err(Error::Format("save has no map or position".into()));
        }
        // Saves from before the five usable-item slots had one quick item: the Estus Flask
        // first, that item next.
        if !has_items {
            s.items = crate::equip::Equipment::default().items;
            if s.quick > 0 && s.quick != crate::equip::ESTUS {
                s.items[1] = s.quick;
            }
            s.fill_items = true;
        }
        s.flags.sort_unstable();
        Ok(s)
    }

    /// The save for resuming now. A dead hero resumes as the respawn would leave him: at the
    /// bonfire (or spawn) with full HP and Estus, his souls in a bloodstain.
    pub fn capture(map: &str, world: &crate::game::World, flags: &crate::talk::Flags, class: i32) -> Option<Save> {
        let (_, h) = world.hero.as_ref()?;
        let mut flags: Vec<(i64, bool)> = flags.iter().map(|(&k, &v)| (k, v)).collect();
        flags.sort_unstable();
        let mut s = Save {
            class,
            map: map.to_string(),
            pos: h.body.pos,
            facing: h.facing,
            cam: (world.cam_yaw, world.cam_pitch),
            hp: h.hp,
            estus: h.estus.charges,
            estus_max: h.estus.max,
            deaths: world.deaths,
            home: world.home.clone(),
            progress: world.progress.clone(),
            inventory: world.inventory.items.clone(),
            equipment: world.equipment.ids,
            items: world.equipment.items,
            quick: world.equipment.quick,
            ammo: world.equipment.ammo,
            fill_items: false,
            spells: Some((world.equipment.spells, world.equipment.spell, world.equipment.casts)),
            flags,
            playtime: 0.0,
        };
        if h.dead() {
            s.progress.die(world.last_ground);
            s.deaths += 1;
            (s.pos, s.facing) = world.spawn;
            if let Some(home) = &world.home {
                (s.map, s.pos, s.facing) = (home.map.clone(), home.pos, home.facing);
            }
            s.hp = h.max_hp;
            let mut e = h.estus;
            e.refill();
            s.estus = e.charges;
        }
        Some(s)
    }

    pub fn read(path: &Path) -> Result<Save> {
        Save::parse(&std::fs::read_to_string(path)?)
    }

    /// Writes atomically: a temporary file next to `path`, then a rename over it (a crash
    /// mid-write leaves the previous save intact).
    pub fn write(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(self.to_text().as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// Save slots, as in DS1's load screen.
pub const SLOTS: usize = 4;

/// Default save folder: `$OPENDS_SAVE_DIR`, else `~/.opends` (`%USERPROFILE%` on Windows), else
/// the working directory.
pub fn default_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("OPENDS_SAVE_DIR") {
        return p.into();
    }
    match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        Some(h) => PathBuf::from(h).join(".opends"),
        None => ".".into(),
    }
}

/// Slot `n`'s file (0-based): `slot1.txt` .. `slot4.txt` in `dir`.
pub fn slot_path(dir: &Path, n: usize) -> PathBuf {
    dir.join(format!("slot{}.txt", n + 1))
}

/// Moves the single save of older builds (`save.txt`) into the first empty slot. Returns the
/// slot it went to.
pub fn migrate(dir: &Path) -> Option<usize> {
    let old = dir.join("save.txt");
    if !old.exists() {
        return None;
    }
    let n = (0..SLOTS).find(|&n| !slot_path(dir, n).exists())?;
    std::fs::rename(&old, slot_path(dir, n)).ok()?;
    Some(n)
}

/// "3h 24m" (minutes only under an hour: "12m").
pub fn format_playtime(secs: f64) -> String {
    let m = (secs.max(0.0) / 60.0) as u64;
    if m < 60 {
        format!("{m}m")
    } else {
        format!("{}h {:02}m", m / 60, m % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Save {
        Save {
            class: 3004,
            map: "m10_01_00_00".into(),
            pos: [-107.6, -33.6, -37.6],
            facing: 1.9198622,
            cam: (0.1, -0.35),
            hp: 412.5,
            estus: 3,
            estus_max: 5,
            deaths: 7,
            home: Some(Home { map: "m10_02_00_00".into(), pos: [-50.0, -60.0, 55.0], facing: -0.5 }),
            progress: Progress { attrs: [11, 8, 12, 13, 13, 11, 9, 11], level: 4, souls: 1234, humanity: 2, bloodstain: Some(Bloodstain { pos: [1.0, 2.0, 3.0], souls: 99, humanity: 1 }), human: true, kindled: vec![(1020, 20)], estus_level: 3, locked_gestures: 1 << 7 | 1 << 14, bought: vec![(1207, 3)], name: "Sir Ophias  of Thorolund".into() },
            inventory: vec![Item { kind: ItemKind::Goods, id: 2010, num: 1 }, Item { kind: ItemKind::Weapon, id: 400000, num: 1 }, Item { kind: ItemKind::Protector, id: 391000, num: 2 }, Item { kind: ItemKind::Accessory, id: 100, num: 1 }],
            equipment: [400000, 1450000, 390000, 391000, 392000, 393000, 100, -1, 1200000, 900000],
            items: [201, 400, -1, 292, -1],
            quick: 400,
            ammo: [2000000, -1, 2100000, -1],
            fill_items: false,
            spells: Some(([4000, -1, 4100, -1, -1, -1, -1, -1, -1, -1, -1, 5000], 2, [7, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 5])),
            flags: vec![(-5, false), (11010000, true), (16, true), (11810105, false)].into_iter().collect::<std::collections::BTreeMap<_, _>>().into_iter().collect(),
            playtime: 120_240.0,
        }
    }

    #[test]
    fn a_save_reads_back_exactly() {
        let s = sample();
        let text = s.to_text();
        assert!(text.starts_with("opends-save 1\n"));
        assert_eq!(Save::parse(&text).unwrap(), s);
        // CRLF (edited on Windows) and blank lines read the same.
        assert_eq!(Save::parse(&text.replace('\n', "\r\n\r\n")).unwrap(), s);
        let bare = Save { home: None, progress: Progress { bloodstain: None, name: String::new(), ..s.progress.clone() }, inventory: vec![], flags: vec![], ..s };
        assert_eq!(Save::parse(&bare.to_text()).unwrap(), bare);
    }

    #[test]
    fn bad_saves_are_refused_and_new_keys_skipped() {
        assert!(Save::parse("").is_err());
        assert!(Save::parse("hello 1\nmap m\npos 0 0 0\n").is_err(), "not a save");
        assert!(Save::parse("opends-save 99\nmap m\npos 0 0 0\n").is_err(), "newer format");
        assert!(Save::parse("opends-save 1\nmap m\n").is_err(), "no position");
        assert!(Save::parse("opends-save 1\nmap m\npos 0 x 0\n").is_err(), "garbled number");
        assert!(Save::parse("opends-save 1\nmap m\npos 0 0 0\nitem sword 1 1\n").is_err(), "unknown item kind");
        let s = Save::parse("opends-save 1\nmap m10_00_00_00\npos 1 2 3\nweather rain\n").unwrap();
        assert_eq!((s.map.as_str(), s.pos), ("m10_00_00_00", [1.0, 2.0, 3.0]));
        assert_eq!(s.equipment, crate::equip::BARE);
        assert_eq!((s.quick, s.items, s.ammo), (crate::equip::ESTUS, [crate::equip::ESTUS, -1, -1, -1, -1], [-1; 4]));
        // Saves from before the Asylum start without a flask keep the full one.
        assert_eq!(s.estus_max, crate::actor::ESTUS_MAX);
        assert_eq!(s.spells, None, "the class's spells, filled in once loaded");
        // Saves from before the five usable-item slots: the Estus Flask, then their one item.
        let s = Save::parse("opends-save 1\nmap m\npos 0 0 0\nquick 400\n").unwrap();
        assert_eq!((s.quick, s.items, s.fill_items), (400, [crate::equip::ESTUS, 400, -1, -1, -1], true));
        // Saves from before the second weapon slots: 8 ids, the spares stay empty.
        let s = Save::parse("opends-save 1\nmap m\npos 0 0 0\nequipment 1 2 3 4 5 6 7 8\n").unwrap();
        assert_eq!(s.equipment, [1, 2, 3, 4, 5, 6, 7, 8, 900000, 900000]);
        assert!(Save::parse("opends-save 1\nmap m\npos 0 0 0\nequipment 1 2 3\n").is_err(), "too few worn slots");
        // Saves from before the twelve attunement slots: ten spells, the last two empty.
        let s = Save::parse("opends-save 1\nmap m\npos 0 0 0\nspells 1 3000 3010 -1 -1 -1 -1 -1 -1 -1 -1\ncasts 30 20 0 0 0 0 0 0 0 0\n").unwrap();
        assert_eq!(s.spells, Some(([3000, 3010, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1], 1, [30, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
    }

    /// Four save slots, each labelled with class, level and play time: an early build's single
    /// save moves into slot 1, and play time reads back.
    #[test]
    fn the_old_save_moves_into_the_first_free_slot() {
        let dir = std::env::temp_dir().join(format!("opends-slots-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(migrate(&dir), None, "nothing to move");
        sample().write(&dir.join("save.txt")).unwrap();
        assert_eq!(migrate(&dir), Some(0));
        assert!(!dir.join("save.txt").exists());
        assert_eq!(Save::read(&slot_path(&dir, 0)).unwrap().playtime, 120_240.0);
        sample().write(&dir.join("save.txt")).unwrap();
        assert_eq!(migrate(&dir), Some(1), "slot 1 is taken");
        assert_eq!(slot_path(&dir, 3).file_name().unwrap(), "slot4.txt");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((format_playtime(120_240.0), format_playtime(59.0), format_playtime(725.0)), ("33h 24m".into(), "0m".into(), "12m".into()));
    }

    #[test]
    fn writing_replaces_the_file_atomically() {
        let dir = std::env::temp_dir().join(format!("opends-save-test-{}", std::process::id()));
        let path = dir.join("nested").join("save.txt");
        let mut s = sample();
        s.write(&path).unwrap();
        assert_eq!(Save::read(&path).unwrap(), s);
        s.progress.souls = 0;
        s.write(&path).unwrap();
        assert_eq!(Save::read(&path).unwrap().progress.souls, 0);
        assert!(!path.with_extension("tmp").exists(), "no temporary file left behind");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
