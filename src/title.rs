//! Title screen: PRESS START, then LOAD GAME (a save slot) / NEW GAME / QUIT, the class and
//! gift choice, the slot to save in and the "overwrite?" confirmation. Words come from the game's own menu text
//! (`menu.msgbnd` FMG 77/80), the logo from the `Title` texture in `/menu/menu_0`.
//! Drawing lives in the player; this module is the state machine and its data, so it can be
//! tested without a window.
use crate::dds::Image;
use crate::equip::{init_ids, LEFT, RIGHT};
use crate::gameparam::GameParams;
use crate::inventory::{ItemKind, ItemNames};
use crate::progress::Progress;
use crate::vfs::Vfs;
use std::collections::HashMap;

/// The first CharaInitParam class row (Warrior); the ten classes follow it.
pub const FIRST_CLASS: i32 = 3000;
pub const CLASSES: i32 = 10;
/// A new game starts in the Northern Undead Asylum cell, as in DS1.
pub const NEW_GAME_MAP: &str = "m18_01_00_00";

/// `menu.msgbnd` FMG 77 (menu labels) ids.
const PRESS_START: i32 = 130000;
const NEW_GAME: i32 = 130001;
const LOAD_GAME: i32 = 130002;
/// FMG 123 (the PC version's title page): "Quit Dark Souls".
const QUIT: i32 = 130012;
const CLASS_NAMES: i32 = 132020;
const CLASS_TEXT: i32 = 132320;
/// FMG 80 (help lines): "Select class", "Select gift".
const SELECT_CLASS: i32 = 42102;
const SELECT_GIFT: i32 = 42103;
/// The gifts are CharaInitParam rows 2400 ("None") ..= 2408, in the order of their names and
/// descriptions (FMG 77 132050.., 132350..).
pub const FIRST_GIFT: i32 = 2400;
pub const GIFTS: i32 = 9;
const GIFT_NAMES: i32 = 132050;
const GIFT_TEXT: i32 = 132350;

/// The game's menu strings (FMG 77 labels and FMG 80 help lines; their ids don't overlap),
/// the PC title page's (FMG 123, whose ids meet FMG 77's), and the dialog boxes' (FMG 78).
#[derive(Default)]
pub struct MenuText(HashMap<i32, String>, HashMap<i32, String>, HashMap<i32, String>);

impl MenuText {
    pub fn load(vfs: &Vfs) -> MenuText {
        let (mut m, mut pc, mut dialog) = (HashMap::new(), HashMap::new(), HashMap::new());
        match crate::character::read_bnd(vfs, "/msg/ENGLISH/menu.msgbnd.dcx") {
            Ok(files) => {
                for f in files.iter().filter(|f| f.id == 77 || f.id == 80) {
                    if let Ok(t) = crate::fmg::parse(&f.data) {
                        m.extend(t.entries.into_iter().filter(|(_, s)| !s.is_empty()));
                    }
                }
                for f in files.iter().filter(|f| f.id == 123) {
                    if let Ok(t) = crate::fmg::parse(&f.data) {
                        pc.extend(t.entries.into_iter().filter(|(_, s)| !s.is_empty()));
                    }
                }
                for f in files.iter().filter(|f| f.id == 78) {
                    if let Ok(t) = crate::fmg::parse(&f.data) {
                        dialog.extend(t.entries.into_iter().filter(|(_, s)| !s.is_empty()));
                    }
                }
            }
            Err(e) => crate::logln!("menu text: {e}"),
        }
        MenuText(m, pc, dialog)
    }

    /// The dialog box string `id` (FMG 78), or `fallback`.
    pub fn dialog(&self, id: i32, fallback: &str) -> String {
        self.2.get(&id).cloned().unwrap_or_else(|| fallback.to_string())
    }

    /// The PC title page's string `id` (FMG 123), or `fallback`.
    pub fn pc(&self, id: i32, fallback: &str) -> String {
        self.1.get(&id).cloned().unwrap_or_else(|| fallback.to_string())
    }

    /// The string `id`, or `fallback` when the data lacks it.
    pub fn get(&self, id: i32, fallback: &str) -> String {
        self.0.get(&id).cloned().unwrap_or_else(|| fallback.to_string())
    }
}

/// One starting class as the class screen shows it.
#[derive(Debug, Clone)]
pub struct ClassInfo {
    /// CharaInitParam row.
    pub id: i32,
    pub name: String,
    /// Short description lines.
    pub text: Vec<String>,
    pub progress: Progress,
    /// Right and left hand weapon names.
    pub gear: Vec<String>,
}

pub fn classes(gp: &GameParams, text: &MenuText, names: &ItemNames) -> Vec<ClassInfo> {
    const NAMES: [&str; CLASSES as usize] = ["Warrior", "Knight", "Wanderer", "Thief", "Bandit", "Hunter", "Sorcerer", "Pyromancer", "Cleric", "Deprived"];
    (0..CLASSES)
        .filter_map(|i| {
            let id = FIRST_CLASS + i;
            let progress = Progress::from_class(gp, id as i64)?;
            let ids = init_ids(gp, id as i64);
            let gear = [RIGHT, LEFT].iter().filter(|&&s| ids[s] >= 0).map(|&s| names.name(ItemKind::Weapon, ids[s])).collect();
            Some(ClassInfo { id, name: text_or(text, CLASS_NAMES + i, NAMES[i as usize]), text: text_lines(text, CLASS_TEXT + i), progress, gear })
        })
        .collect()
}

/// One gift as the gift screen shows it.
#[derive(Debug, Clone)]
pub struct GiftInfo {
    /// CharaInitParam row.
    pub id: i32,
    pub name: String,
    pub text: Vec<String>,
    /// What it gives: "Black Firebomb x10".
    pub items: Vec<String>,
}

pub fn gifts(gp: &GameParams, text: &MenuText, names: &ItemNames) -> Vec<GiftInfo> {
    const NAMES: [&str; GIFTS as usize] = ["None", "Goddess's Blessing", "Black Firebomb", "Twin Humanities", "Binoculars", "Pendant", "Master Key", "Tiny Being's Ring", "Old Witch's Ring"];
    (0..GIFTS)
        .map(|i| {
            let id = FIRST_GIFT + i;
            let given = crate::inventory::init_goods(gp, id as i64).into_iter().chain(crate::equip::init_pieces(gp, id as i64).into_iter().map(|(_, it)| it));
            let items = given.map(|it| if it.num > 1 { format!("{} x{}", names.name(it.kind, it.id), it.num) } else { names.name(it.kind, it.id) }).collect();
            GiftInfo { id, name: text_or(text, GIFT_NAMES + i, NAMES[i as usize]), text: text_lines(text, GIFT_TEXT + i), items }
        })
        .collect()
}

fn text_or(t: &MenuText, id: i32, fallback: &str) -> String {
    t.get(id, fallback)
}

fn text_lines(t: &MenuText, id: i32) -> Vec<String> {
    t.get(id, "").lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Which page of the title is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    PressStart,
    Main,
    /// DS1's "Create Character" page (part 1, 0:04-0:50; menu.drb T02): the fields, the
    /// class's stats and gear, `field` under the cursor.
    Create,
    /// The class list over it (menu.drb T02-01's parchment).
    Class,
    /// A on Name: DS1's box "Enter character name" (menu FMG 78 42002) with a lone OK, over the
    /// page (part 1, 0:05.2-0:06.0).
    NamePrompt,
    /// Typing the name into the Name bar, a "_" after it (0:06-0:13: "O", "Op_" .. "Ophias_").
    Name,
    /// ACCEPT with no name: "Character name required" (FMG 78 42001) with a lone OK.
    NameRequired,
    /// The gift list over it.
    Gift,
    /// LOAD GAME's slot list.
    Load,
    /// The slot a new game saves in.
    Slot,
    /// Starting a new game over a used slot.
    Confirm,
}

/// The Create page's fields, as menu.drb T02-02 numbers its cursor rows: Name, Sex, Class,
/// Gift, Physique (left), Face, Hair, Color (right), Customize, ACCEPT. Class and Gift are
/// chosen here; the others need the name entry and FaceGen (not built).
pub const FIELD_NAME: usize = 0;
pub const FIELD_CLASS: usize = 2;
pub const FIELD_GIFT: usize = 3;
pub const FIELD_CUSTOMIZE: usize = 8;
pub const FIELD_ACCEPT: usize = 9;
/// The cursor's walk with up and down: the left column, the right one, then ACCEPT and
/// Customize as they stand left to right.
pub const FIELD_ORDER: [usize; 10] = [0, 1, 2, 3, 4, 5, 6, 7, 9, 8];

/// The longest name [?]: DS1's limit isn't in its data; 16 characters, as the Name bar holds.
pub const NAME_MAX: usize = 16;

/// A pad has no keyboard: up and down turn the last letter through these (DS1's consoles open
/// their system keyboard instead).
pub const PAD_LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    LoadGame,
    NewGame,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Ok,
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Load this slot.
    LoadGame(usize),
    /// Start over with this CharaInitParam class and gift row, saving in this slot.
    NewGame(i32, i32, usize),
    Quit,
}

pub struct Title {
    pub screen: Screen,
    /// Which save slots hold a game.
    pub slots: Vec<bool>,
    /// Selection on the main page, the class, gift and slot pages and the Yes/No confirmation
    /// (0 = Yes).
    pub sel: usize,
    pub class: usize,
    pub gift: usize,
    pub slot: usize,
    pub confirm: usize,
    pub classes: usize,
    /// The Create page's field under the cursor ([`FIELD_ORDER`]).
    pub field: usize,
    /// Whether the class and the gift have been chosen (DS1's fields stay blank until then,
    /// and ACCEPT waits for them).
    pub chosen: [bool; 2],
    /// The class or gift before its list opened (B restores it).
    undo: usize,
    /// The character's name (DS1's Name field).
    pub name: String,
    /// The name before typing began (B restores it).
    name_undo: String,
}

impl Title {
    /// `slots`: which save slots are in use (at least one slot).
    pub fn new(slots: Vec<bool>, classes: usize) -> Title {
        let slots = if slots.is_empty() { vec![false] } else { slots };
        Title { screen: Screen::PressStart, slots, sel: 0, class: 0, gift: 0, slot: 0, confirm: 1, classes: classes.max(1), field: FIELD_NAME, chosen: [false; 2], undo: 0, name: String::new(), name_undo: String::new() }
    }

    /// Typed text goes into the name while it is being entered (control characters dropped,
    /// up to [`NAME_MAX`]).
    pub fn type_text(&mut self, text: &str) {
        if self.screen != Screen::Name {
            return;
        }
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.name.chars().count() < NAME_MAX {
                self.name.push(c);
            }
        }
    }

    /// Backspace (a pad's left): the last letter goes.
    pub fn erase(&mut self) {
        if self.screen == Screen::Name {
            self.name.pop();
        }
    }

    /// A pad's right: a new letter, "A", to turn with up and down.
    pub fn add_letter(&mut self) {
        if self.screen == Screen::Name && self.name.chars().count() < NAME_MAX {
            self.name.push('A');
        }
    }

    /// A pad's up and down: the last letter turns through [`PAD_LETTERS`] (an empty name
    /// starts one).
    fn turn_letter(&mut self, up: bool) {
        let letters: Vec<char> = PAD_LETTERS.chars().collect();
        let Some(last) = self.name.pop() else {
            self.name.push(if up { letters[0] } else { letters[letters.len() - 1] });
            return;
        };
        let n = letters.len();
        let at = letters.iter().position(|&c| c == last).map_or(0, |i| if up { (i + 1) % n } else { (i + n - 1) % n });
        self.name.push(letters[at]);
    }

    /// ACCEPT can be pressed: a class and a gift chosen.
    pub fn can_accept(&self) -> bool {
        self.chosen == [true; 2]
    }

    pub fn has_save(&self) -> bool {
        self.slots.iter().any(|&s| s)
    }

    /// The main page's entries in DS1's order (part 1, 0:00: NEW GAME, LOAD GAME, PC
    /// settings, Key settings, Quit Dark Souls): LOAD GAME only with a save to load; the
    /// settings pages aren't built.
    pub fn entries(&self) -> Vec<Entry> {
        let mut e = vec![Entry::NewGame];
        if self.has_save() {
            e.push(Entry::LoadGame);
        }
        e.push(Entry::Quit);
        e
    }

    pub fn key(&mut self, k: Key) -> Option<Outcome> {
        let wrap = |i: usize, n: usize, up: bool| if up { (i + n - 1) % n } else { (i + 1) % n };
        match (self.screen, k) {
            // The cursor starts on LOAD GAME when there is a game to load (part 1, 0:00).
            (Screen::PressStart, Key::Ok) => {
                self.screen = Screen::Main;
                self.sel = self.entries().iter().position(|&e| e == Entry::LoadGame).unwrap_or(0);
            }
            (Screen::PressStart, _) => {}
            (Screen::Main, Key::Up | Key::Down) => self.sel = wrap(self.sel, self.entries().len(), k == Key::Up),
            (Screen::Main, Key::Back) => self.screen = Screen::PressStart,
            (Screen::Main, Key::Ok) => match self.entries()[self.sel.min(self.entries().len() - 1)] {
                Entry::LoadGame => {
                    self.slot = self.slots.iter().position(|&s| s).unwrap_or(0);
                    self.screen = Screen::Load;
                }
                Entry::NewGame => {
                    (self.screen, self.field, self.chosen, self.class, self.gift) = (Screen::Create, FIELD_NAME, [false; 2], 0, 0);
                    self.name.clear();
                }
                Entry::Quit => return Some(Outcome::Quit),
            },
            (Screen::Create, Key::Up | Key::Down) => {
                let at = FIELD_ORDER.iter().position(|&f| f == self.field).unwrap_or(0);
                self.field = FIELD_ORDER[wrap(at, FIELD_ORDER.len(), k == Key::Up)];
            }
            (Screen::Create, Key::Back) => self.screen = Screen::Main,
            (Screen::Create, Key::Ok) => match self.field {
                FIELD_NAME => self.screen = Screen::NamePrompt,
                FIELD_CLASS => (self.undo, self.screen) = (self.class, Screen::Class),
                FIELD_GIFT => (self.undo, self.screen) = (self.gift, Screen::Gift),
                FIELD_ACCEPT if self.can_accept() && self.name.trim().is_empty() => self.screen = Screen::NameRequired,
                FIELD_ACCEPT if self.can_accept() => {
                    // With no save at all there is nothing to choose: slot 1.
                    if !self.has_save() {
                        self.slot = 0;
                        return Some(self.new_game());
                    }
                    self.slot = self.slots.iter().position(|&s| !s).unwrap_or(0);
                    self.screen = Screen::Slot;
                }
                _ => {}
            },
            (Screen::NamePrompt, Key::Ok) => (self.name_undo, self.screen) = (self.name.clone(), Screen::Name),
            (Screen::NamePrompt, Key::Back) => self.screen = Screen::Create,
            (Screen::NamePrompt, _) => {}
            (Screen::Name, Key::Up | Key::Down) => self.turn_letter(k == Key::Up),
            (Screen::Name, Key::Ok) => (self.name, self.screen) = (self.name.trim().to_string(), Screen::Create),
            (Screen::Name, Key::Back) => (self.name, self.screen) = (std::mem::take(&mut self.name_undo), Screen::Create),
            (Screen::NameRequired, Key::Ok | Key::Back) => (self.field, self.screen) = (FIELD_NAME, Screen::Create),
            (Screen::NameRequired, _) => {}
            (Screen::Class, Key::Up | Key::Down) => self.class = wrap(self.class, self.classes, k == Key::Up),
            (Screen::Class, Key::Back) => (self.class, self.screen) = (self.undo, Screen::Create),
            (Screen::Class, Key::Ok) => (self.chosen[0], self.screen) = (true, Screen::Create),
            (Screen::Gift, Key::Up | Key::Down) => self.gift = wrap(self.gift, GIFTS as usize, k == Key::Up),
            (Screen::Gift, Key::Back) => (self.gift, self.screen) = (self.undo, Screen::Create),
            (Screen::Gift, Key::Ok) => (self.chosen[1], self.screen) = (true, Screen::Create),
            (Screen::Load | Screen::Slot, Key::Up | Key::Down) => self.slot = wrap(self.slot, self.slots.len(), k == Key::Up),
            (Screen::Load, Key::Back) => self.screen = Screen::Main,
            (Screen::Load, Key::Ok) => {
                if self.slots[self.slot] {
                    return Some(Outcome::LoadGame(self.slot));
                }
            }
            (Screen::Slot, Key::Back) => self.screen = Screen::Create,
            (Screen::Slot, Key::Ok) => {
                if !self.slots[self.slot] {
                    return Some(self.new_game());
                }
                // Default to No: the save is the player's progress.
                self.confirm = 1;
                self.screen = Screen::Confirm;
            }
            (Screen::Confirm, Key::Up | Key::Down) => self.confirm = 1 - self.confirm,
            (Screen::Confirm, Key::Back) => self.screen = Screen::Slot,
            (Screen::Confirm, Key::Ok) => {
                if self.confirm == 0 {
                    return Some(self.new_game());
                }
                self.screen = Screen::Slot;
            }
        }
        None
    }

    fn new_game(&self) -> Outcome {
        Outcome::NewGame(FIRST_CLASS + self.class as i32, FIRST_GIFT + self.gift as i32, self.slot)
    }
}

/// The page's strings that come from the game.
pub struct Words {
    pub press_start: String,
    pub new_game: String,
    pub load_game: String,
    pub quit: String,
    pub select_class: String,
    pub select_gift: String,
    /// "Create Character" (menu FMG 77 130021).
    pub create: String,
    /// The Create page's field labels by field number (Name has none: the name fills its
    /// row): FMG 76 101001/101017/101014 (Sex, Class, Gift), 77 133100-133103, 132080, 76 3004.
    pub fields: [String; 10],
    /// Its help line per field (FMG 80 42100-42109).
    pub help: [String; 10],
    /// The name's boxes: "Enter character name" (FMG 78 42002) and "Character name required"
    /// (42001).
    pub enter_name: String,
    pub name_required: String,
}

impl Words {
    pub fn new(t: &MenuText) -> Words {
        let s = |x: &str| x.to_string();
        Words {
            create: t.get(130021, "Create Character"),
            fields: [s(""), s("Sex"), s("Class"), s("Gift"), t.get(133100, "Physique"), t.get(133101, "Face"), t.get(133102, "Hair"), t.get(133103, "Color"), t.get(132080, "Customize"), s("ACCEPT")],
            help: [
                t.get(42101, "Enter name"),
                t.get(42100, "Select sex"),
                t.get(SELECT_CLASS, "Select class"),
                t.get(SELECT_GIFT, "Select gift"),
                t.get(42104, "Select physique"),
                t.get(42105, "Select face"),
                t.get(42106, "Select hair"),
                t.get(42107, "Select hair and eye color"),
                t.get(42107, "Select hair and eye color"),
                t.get(42109, "Confirm character"),
            ],
            press_start: t.get(PRESS_START, "PRESS START BUTTON"),
            new_game: t.get(NEW_GAME, "NEW GAME"),
            load_game: t.get(LOAD_GAME, "LOAD GAME"),
            quit: t.pc(QUIT, "Quit Dark Souls"),
            select_class: t.get(SELECT_CLASS, "Select class"),
            select_gift: t.get(SELECT_GIFT, "Select gift"),
            enter_name: t.dialog(42002, "Enter character name"),
            name_required: t.dialog(42001, "Character name required"),
        }
    }
}

/// The `Title` texture is a 512x512 atlas: the DARK SOULS logo cut into three 512-wide strips
/// stacked 170 px apart (the third strip ends where the logo ends, at x 152), and the
/// subtitle to the right of the third strip (the English `menu_local`'s "PREPARE TO / DIE(TM)
/// EDITION"; the base pack's is the console "with ARTORIAS OF THE ABYSS EDITION"). The cut
/// was measured on the PTDE texture: the strips join with no overlap, and the subtitle is
/// separated from the logo by empty columns.
const STRIP_H: usize = 170;
const LOGO_TAIL: usize = 152;
/// The PC subtitle's two lines (lit 179..500, 346..431) with the glow's margin.
const SUBTITLE: [usize; 4] = [172, 340, 508, 438];

/// The logo joined into one image and the subtitle, from the menu's `Title` texture.
pub fn logo(vfs: &Vfs) -> Option<(Image, Image)> {
    let t = crate::icons::menu_textures(vfs, |n| n == "Title").remove("Title")?;
    let mut img = crate::dds::decode(&t).ok()?;
    if img.w != 512 || img.h != 512 {
        return None;
    }
    // Opaque glowing letters on black, made for additive blending: brightness becomes alpha,
    // so normal alpha blending gives the same glow over any background.
    for p in img.rgba.chunks_mut(4) {
        let a = p[0].max(p[1]).max(p[2]);
        for c in &mut p[..3] {
            *c = if a == 0 { 0 } else { (*c as u32 * 255 / a as u32) as u8 };
        }
        p[3] = a;
    }
    let crop = |x0: usize, y0: usize, x1: usize, y1: usize| {
        let mut out = Image { w: x1 - x0, h: y1 - y0, rgba: Vec::with_capacity((x1 - x0) * (y1 - y0) * 4) };
        for y in y0..y1 {
            out.rgba.extend_from_slice(&img.rgba[(y * img.w + x0) * 4..(y * img.w + x1) * 4]);
        }
        out
    };
    let strips = [crop(0, 0, 512, STRIP_H), crop(0, STRIP_H, 512, 2 * STRIP_H), crop(0, 2 * STRIP_H, LOGO_TAIL, 3 * STRIP_H)];
    let w: usize = strips.iter().map(|s| s.w).sum();
    let mut joined = Image { w, h: STRIP_H, rgba: vec![0; w * STRIP_H * 4] };
    let mut x0 = 0;
    for s in &strips {
        for y in 0..STRIP_H {
            let dst = (y * w + x0) * 4;
            joined.rgba[dst..dst + s.w * 4].copy_from_slice(&s.rgba[y * s.w * 4..(y + 1) * s.w * 4]);
        }
        x0 += s.w;
    }
    let [sx0, sy0, sx1, sy1] = SUBTITLE;
    Some((joined, crop(sx0, sy0, sx1, sy1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Moves the Create page's cursor to `field`.
    fn to(t: &mut Title, field: usize) {
        for _ in 0..FIELD_ORDER.len() {
            if t.field == field {
                return;
            }
            t.key(Key::Down);
        }
        panic!("no field {field}");
    }

    /// DS1's Create Character page (part 1, 0:04-0:50): the cursor walks the fields, A on
    /// Class or Gift opens its list, B there restores the old pick, ACCEPT waits for both.
    #[test]
    fn press_start_then_new_game_creates_a_character() {
        let mut t = Title::new(vec![false; 4], 10);
        assert_eq!(t.key(Key::Down), None, "PRESS START waits for confirm");
        assert_eq!(t.screen, Screen::PressStart);
        t.key(Key::Ok);
        assert_eq!(t.entries(), [Entry::NewGame, Entry::Quit], "no LOAD GAME without a save");
        t.key(Key::Ok);
        assert_eq!((t.screen, t.field, t.chosen), (Screen::Create, FIELD_NAME, [false; 2]), "on Name, nothing chosen");
        t.key(Key::Up);
        assert_eq!(t.field, FIELD_CUSTOMIZE, "the walk wraps to Customize");
        t.key(Key::Up);
        assert_eq!(t.field, FIELD_ACCEPT);
        assert_eq!(t.key(Key::Ok), None);
        assert_eq!(t.screen, Screen::Create, "ACCEPT waits for a class and a gift");
        to(&mut t, 1);
        t.key(Key::Ok);
        assert_eq!(t.screen, Screen::Create, "Sex isn't built: A does nothing");
        to(&mut t, FIELD_CLASS);
        t.key(Key::Ok);
        assert_eq!(t.screen, Screen::Class);
        t.key(Key::Up);
        assert_eq!(t.class, 9, "the class list wraps");
        t.key(Key::Back);
        assert_eq!((t.screen, t.class, t.chosen[0]), (Screen::Create, 0, false), "B restores the old class");
        t.key(Key::Ok);
        t.key(Key::Down);
        t.key(Key::Down);
        t.key(Key::Ok);
        assert_eq!((t.screen, t.class, t.chosen[0]), (Screen::Create, 2, true));
        to(&mut t, FIELD_GIFT);
        t.key(Key::Ok);
        assert_eq!(t.screen, Screen::Gift);
        t.key(Key::Up);
        assert_eq!(t.gift, GIFTS as usize - 1, "the gift list wraps");
        t.key(Key::Down);
        t.key(Key::Ok);
        assert!(t.can_accept());
        to(&mut t, FIELD_ACCEPT);
        assert_eq!(t.key(Key::Ok), None);
        assert_eq!(t.screen, Screen::NameRequired, "no name: \"Character name required\"");
        t.key(Key::Ok);
        assert_eq!((t.screen, t.field), (Screen::Create, FIELD_NAME), "back on Name");
        enter_name(&mut t, "Ophias");
        to(&mut t, FIELD_ACCEPT);
        assert_eq!(t.key(Key::Ok), Some(Outcome::NewGame(3002, 2400, 0)), "no save: slot 1, no questions");
    }

    /// A on Name, OK in "Enter character name", the letters, then Enter.
    fn enter_name(t: &mut Title, name: &str) {
        to(t, FIELD_NAME);
        t.key(Key::Ok);
        t.key(Key::Ok);
        t.type_text(name);
        t.key(Key::Ok);
    }

    /// DS1's name entry (part 1, 0:04-0:14): A on Name opens "Enter character name" with OK;
    /// then the letters go into the Name bar; Enter keeps them, B goes back to the old name.
    /// A pad turns letters with up and down, right adds one, left takes one away.
    #[test]
    fn the_name_is_typed_into_the_name_bar_after_the_prompt() {
        let mut t = Title::new(vec![false; 4], 10);
        t.key(Key::Ok);
        t.key(Key::Ok);
        t.type_text("x");
        assert_eq!(t.name, "", "letters only while the name is being entered");
        t.key(Key::Ok);
        assert_eq!(t.screen, Screen::NamePrompt, "the prompt first");
        t.key(Key::Back);
        assert_eq!(t.screen, Screen::Create, "B leaves the prompt");
        t.key(Key::Ok);
        t.key(Key::Ok);
        assert_eq!(t.screen, Screen::Name);
        t.type_text("Oph\u{8}ias");
        assert_eq!(t.name, "Ophias", "control characters dropped");
        t.erase();
        t.type_text("s");
        t.key(Key::Ok);
        assert_eq!((t.screen, t.name.as_str()), (Screen::Create, "Ophias"));
        t.key(Key::Ok);
        t.key(Key::Ok);
        t.type_text(" the Brave and Bold Knight");
        assert_eq!(t.name.chars().count(), NAME_MAX, "up to the most");
        t.key(Key::Back);
        assert_eq!((t.screen, t.name.as_str()), (Screen::Create, "Ophias"), "B: the old name back");
        // A pad: up turns the last letter, right adds an "A", left takes the last away.
        t.key(Key::Ok);
        t.key(Key::Ok);
        t.key(Key::Up);
        assert_eq!(t.name, "Ophiat");
        t.add_letter();
        t.key(Key::Down);
        t.key(Key::Down);
        assert_eq!(t.name, "Ophiat9", "down from A wraps to the space, then 9");
        t.erase();
        t.key(Key::Ok);
        assert_eq!(t.name, "Ophiat");
        // An empty name on a pad: up starts with "A".
        t.key(Key::Ok);
        t.key(Key::Ok);
        for _ in 0..6 {
            t.erase();
        }
        t.key(Key::Up);
        t.key(Key::Ok);
        assert_eq!(t.name, "A");
        // A name of spaces is no name.
        t.key(Key::Ok);
        t.key(Key::Ok);
        t.erase();
        t.type_text("   ");
        t.key(Key::Ok);
        assert_eq!(t.name, "", "trimmed");
    }

    /// A new game picks a slot (the first free one is offered); a used one asks first and
    /// defaults to No.
    #[test]
    fn a_new_game_picks_a_slot_and_asks_before_overwriting() {
        let mut t = Title::new(vec![true, false, true, false], 10);
        t.key(Key::Ok);
        assert_eq!(t.entries(), [Entry::NewGame, Entry::LoadGame, Entry::Quit], "DS1's order");
        assert_eq!(t.sel, 1, "on LOAD GAME");
        t.key(Key::Up);
        t.key(Key::Ok);
        assert_eq!(t.screen, Screen::Create);
        to(&mut t, FIELD_CLASS);
        t.key(Key::Ok);
        t.key(Key::Ok);
        to(&mut t, FIELD_GIFT);
        t.key(Key::Ok);
        t.key(Key::Down);
        t.key(Key::Ok);
        enter_name(&mut t, "Solaire");
        to(&mut t, FIELD_ACCEPT);
        assert_eq!(t.key(Key::Ok), None);
        assert_eq!((t.screen, t.slot), (Screen::Slot, 1), "the first free slot");
        t.key(Key::Back);
        assert_eq!(t.screen, Screen::Create, "back to the page");
        t.key(Key::Ok);
        t.key(Key::Down);
        assert_eq!(t.key(Key::Ok), None, "slot 3 is used");
        assert_eq!(t.screen, Screen::Confirm);
        assert_eq!(t.key(Key::Ok), None, "No keeps the save");
        assert_eq!(t.screen, Screen::Slot);
        t.key(Key::Ok);
        t.key(Key::Up);
        assert_eq!(t.key(Key::Ok), Some(Outcome::NewGame(3000, 2401, 2)), "Yes overwrites slot 3");
        t.screen = Screen::Slot;
        t.slot = 3;
        assert_eq!(t.key(Key::Ok), Some(Outcome::NewGame(3000, 2401, 3)), "a free slot needs no question");
    }

    #[test]
    fn load_game_lists_the_slots_back_and_quit() {
        let mut t = Title::new(vec![false, true, false, true], 10);
        t.key(Key::Ok);
        t.key(Key::Ok);
        assert_eq!((t.screen, t.slot), (Screen::Load, 1), "starts on the first used slot");
        t.key(Key::Down);
        assert_eq!(t.key(Key::Ok), None, "an empty slot loads nothing");
        t.key(Key::Down);
        assert_eq!(t.key(Key::Ok), Some(Outcome::LoadGame(3)));
        t.key(Key::Back);
        assert_eq!(t.screen, Screen::Main);
        t.key(Key::Back);
        assert_eq!(t.screen, Screen::PressStart);
        t.key(Key::Ok);
        t.key(Key::Up);
        t.key(Key::Up);
        assert_eq!(t.key(Key::Ok), Some(Outcome::Quit), "up from the top wraps to Quit");
    }
}
