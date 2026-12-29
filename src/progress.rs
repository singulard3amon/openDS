//! Character progression: attributes, soul level, souls/humanity, bloodstain and the
//! bonfire level-up menu. Starting values come from CharaInitParam; derived stats use the
//! community-documented DS1 curves (Vitality -> HP, Endurance -> stamina, level cost).

use crate::gameparam::GameParams;

pub const ATTR_NAMES: [&str; 8] = ["Vitality", "Attunement", "Endurance", "Strength", "Dexterity", "Resistance", "Intelligence", "Faith"];
/// CharaInitParam fields for [`ATTR_NAMES`] (Durability = Resistance, Mag = Intelligence, Wil =
/// Attunement). `baseLuc` is 10 for every class and unused: the Pyromancer's Resistance is 12
/// (`baseDurability`), as the original's level-up screen shows (the reference walkthrough, part 1, 12:49).
pub const ATTR_FIELDS: [&str; 8] = ["baseVit", "baseWil", "baseEnd", "baseStr", "baseDex", "baseDurability", "baseMag", "baseFai"];
pub const VIT: usize = 0;
pub const END: usize = 2;
pub const RES: usize = 5;
pub const MAX_ATTR: i64 = 99;
/// Distance at which a bloodstain can be touched.
pub const BLOODSTAIN_REACH: f32 = 1.5;

/// DS1 max HP for Vitality 1..=99: CalcCorrectGraph row 100 (stages 1/15/30/50/99 -> 400/682/1100/
/// 1500/1900), truncated as the level-up screen shows it (Vitality 10: 573, the reference walkthrough
/// part 1, 32:24; the community table had 572 and five more one short).
const HP: [u16; 99] = [
    400, 415, 433, 451, 471, 490, 511, 531, 552, 573, 594, 616, 638, 659, 682, 698, 719, 742, 767, 793,
    821, 849, 878, 908, 938, 970, 1001, 1034, 1066, 1100, 1123, 1147, 1170, 1193, 1216, 1239, 1261, 1283, 1304, 1325,
    1346, 1366, 1386, 1405, 1424, 1442, 1458, 1474, 1489, 1500, 1508, 1517, 1526, 1535, 1544, 1553, 1562, 1571, 1580, 1588,
    1597, 1606, 1615, 1623, 1632, 1641, 1649, 1658, 1666, 1675, 1683, 1692, 1700, 1709, 1717, 1725, 1734, 1742, 1750, 1758,
    1767, 1775, 1783, 1791, 1799, 1807, 1814, 1822, 1830, 1837, 1845, 1852, 1860, 1867, 1874, 1881, 1888, 1894, 1900,
];

/// DS1 stamina for Endurance 8..=40 (darksouls.wiki "Stamina" table); capped at 160.
const STAMINA: [u8; 33] = [89, 90, 91, 93, 95, 97, 98, 100, 102, 104, 106, 108, 110, 112, 115, 117, 119, 121, 124, 126, 129, 131, 133, 136, 139, 141, 144, 146, 149, 152, 154, 157, 160];

/// Costs to reach levels 2..=12 (below the cubic formula's range).
const LOW_COST: [i64; 11] = [673, 690, 707, 724, 741, 758, 775, 793, 811, 829, 847];

/// Status resistances [poison, toxic, bleed, curse] before armour: CalcCorrectGraph 110 and 111
/// at Resistance, 112 at Endurance, 113 at humanity. The reference walkthrough (part 1, 12:49): the
/// Pyromancer (Endurance 11, Resistance 12, humanity 0) shows 44 bleed, 42 poison and 30 curse
/// beyond his armour's; at humanity 1 (32:24) curse is 40. `None` without the curves.
/// Per-type constants of [`base_defences`] (physical, magic, fire, lightning).
pub const BASE_DEF_OFFSET: [f32; 4] = [4.2, -2.8, 5.2, 0.7];

/// DS1's defences before armour (physical, magic, fire, lightning). They grow with soul
/// level along CalcCorrectGraph 102 at the attribute sum (84 for the SL 1 Pyromancer: 16),
/// plus a constant per type measured on the reference Pyromancer (part 1, the status screens at SL
/// 1, 4, 5 and 7 show 20/13/21/16, 24/17/25/21, 25/18/27/22 and 29/22/30/27: 13 of the 16
/// come out exactly, the rest within 2). Each level-up moved all four alike, whether into
/// Strength or Dexterity. What sets the constants (Resistance, Faith, humanity, by the
/// wikis) isn't known yet, so every class gets the Pyromancer's.
pub fn base_defences(gp: &GameParams, p: &Progress) -> [f32; 4] {
    let level = crate::combat::correct(gp, 102, p.attrs.iter().sum()) * 100.0;
    BASE_DEF_OFFSET.map(|o| (level + o).max(0.0))
}

pub fn base_resist(gp: &GameParams, p: &Progress) -> Option<[f32; 4]> {
    if !gp.has("CalcCorrectGraph", 113) {
        return None;
    }
    let g = |row: i64, x: i64| crate::combat::correct(gp, row, x) * 100.0;
    Some([g(110, p.attrs[RES]), g(111, p.attrs[RES]), g(112, p.attrs[END]), g(113, p.humanity.max(0))])
}

pub fn max_hp(vit: i64) -> f32 {
    HP[(vit.clamp(1, 99) - 1) as usize] as f32
}

/// DS1's attunement slots for an Attunement level: none below 10, then one more at 12, 14,
/// 16, 19, 23, 28, 34, 41 and 50.
pub fn attunement_slots(att: i64) -> usize {
    [10, 12, 14, 16, 19, 23, 28, 34, 41, 50].iter().filter(|&&t| att >= t).count()
}

/// DS1's item discovery (fextralife's table): 100 at humanity 0, 150 at 1, then up to 210 at
/// 10 or more; +200 with an item discovery effect (SpEffect state [`ITEM_DISCOVERY_STATE`]:
/// the Covetous Gold Serpent Ring or the Symbol of Avarice, which don't stack). At most 410.
pub fn item_discovery(humanity: i64, bonus: bool) -> i64 {
    const BY_HUMANITY: [i64; 11] = [100, 150, 158, 165, 173, 180, 186, 192, 198, 204, 210];
    BY_HUMANITY[humanity.clamp(0, 10) as usize] + if bonus { 200 } else { 0 }
}

/// SpEffectParam `stateInfo` of the item discovery effects (ring 2100, the Symbol's 6960).
pub const ITEM_DISCOVERY_STATE: i64 = 66;

/// Below Endurance 8 (no starting class has less) the curve is extended by 1 per point.
pub fn max_stamina(end: i64) -> f32 {
    if end < 8 {
        (89 - (8 - end.max(0))) as f32
    } else {
        STAMINA[(end.min(40) - 8) as usize] as f32
    }
}

/// Equip load: 40 + Endurance.
pub fn equip_load(end: i64) -> f32 {
    40.0 + end as f32
}

/// Souls needed to reach soul level `level` (from `level - 1`).
pub fn level_cost(level: i64) -> i64 {
    match level {
        ..=1 => 0,
        2..=12 => LOW_COST[(level - 2) as usize],
        _ => {
            let x = level as f64;
            (0.02 * x.powi(3) + 3.06 * x.powi(2) + 105.6 * x - 895.0).round() as i64
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bloodstain {
    pub pos: [f32; 3],
    pub souls: i64,
    pub humanity: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Progress {
    pub attrs: [i64; 8],
    pub level: i64,
    pub souls: i64,
    /// Soft humanity (counter shown on the HUD).
    pub humanity: i64,
    pub bloodstain: Option<Bloodstain>,
    /// Human form (false: hollow). A new character starts hollow, death hollows, and Reverse
    /// Hollowing at a bonfire (1 humanity) restores it. Hollow, the HUD's humanity digits are
    /// dim ("00" in dark grey).
    pub human: bool,
    /// Bonfires the hero kindled: (bonfire flag, kindling level 10..30).
    pub kindled: Vec<(i64, i64)>,
    /// The Estus Flask's reinforcement, 0..=7 (a Fire Keeper's, one Fire Keeper Soul each): it
    /// heals EquipParamGoods 201 + 2 x level's SpEffect (300, 400 ... 800 HP).
    pub estus_level: i64,
    /// Gestures not learned yet (bit n = DS1's gesture n, [`crate::actor::GESTURE_CLIPS`]).
    /// A new character lacks [`TAUGHT_GESTURES`]; saves from before this field know all.
    pub locked_gestures: u16,
    /// Merchants' limited stock bought so far: (ShopLineupParam row, count). A row whose
    /// count reaches its `sellQuantity` is sold out (its `eventFlag` set then).
    pub bought: Vec<(i64, i64)>,
    /// The name given on the Create page (empty for test starts and older saves: the class
    /// name stands in).
    pub name: String,
}

/// The gestures NPCs teach (talk `c1_66`, 12 scripts): Hurrah! 2, Joy 4, Shrug 5, Praise the
/// Sun 7, Look skyward 10, Well! What is it! 11, Prostration 12, Proper bow 13, Prayer 14.
/// A new character knows the other six: Beckon, Point forward, Bow, Wave, Point up and down.
pub const TAUGHT_GESTURES: u16 = 1 << 2 | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 10 | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 14;

/// The Estus Flask's highest reinforcement (goods 214/215).
pub const ESTUS_LEVEL_MAX: i64 = 7;

/// The Rite of Kindling (goods 2607): bonfires can be kindled past 10, up to 30.
pub const RITE_OF_KINDLING: i64 = 2607;

/// Why Kindle refused (DS1's messages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindleError {
    /// "Cannot kindle in Hollow form".
    Hollow,
    /// "Insufficient humanity".
    NoHumanity,
    /// "Cannot kindle further" (10 without the Rite, 30 with it).
    Full,
}

impl Progress {
    /// How many of ShopLineupParam `row`'s limited stock were bought.
    pub fn bought(&self, row: i64) -> i64 {
        self.bought.iter().find(|b| b.0 == row).map_or(0, |b| b.1)
    }

    /// The tally of `row`, to update.
    pub fn bought_mut(&mut self, row: i64) -> &mut i64 {
        let k = match self.bought.iter().position(|b| b.0 == row) {
            Some(k) => k,
            None => {
                self.bought.push((row, 0));
                self.bought.len() - 1
            }
        };
        &mut self.bought[k].1
    }

    /// Starting attributes, soul level and humanity of a CharaInitParam row.
    pub fn from_class(gp: &GameParams, class: i64) -> Option<Progress> {
        let id = gp.resolve("CharaInitParam", class)?;
        let f = |k: &str| gp.int("CharaInitParam", id, k);
        let mut attrs = [10; 8];
        for (a, k) in attrs.iter_mut().zip(ATTR_FIELDS) {
            *a = f(k).unwrap_or(10).clamp(1, MAX_ATTR);
        }
        Some(Progress { attrs, level: f("soulLv").unwrap_or(1).max(1), souls: f("soul").unwrap_or(0).max(0), humanity: f("baseHeroPoint").unwrap_or(0).max(0), bloodstain: None, human: false, kindled: Vec::new(), estus_level: 0, locked_gestures: TAUGHT_GESTURES, bought: Vec::new(), name: String::new() })
    }

    pub fn max_hp(&self) -> f32 {
        max_hp(self.attrs[VIT])
    }

    pub fn max_stamina(&self) -> f32 {
        max_stamina(self.attrs[END])
    }

    /// Souls needed for the next level.
    pub fn next_cost(&self) -> i64 {
        level_cost(self.level + 1)
    }

    /// Spends souls to raise attribute `attr` by one. Returns false if unaffordable or capped.
    pub fn level_up(&mut self, attr: usize) -> bool {
        let cost = self.next_cost();
        if attr >= self.attrs.len() || self.attrs[attr] >= MAX_ATTR || self.souls < cost {
            return false;
        }
        self.souls -= cost;
        self.attrs[attr] += 1;
        self.level += 1;
        crate::logln!("level up: {} -> {} (SL {}, cost {cost}, souls left {})", ATTR_NAMES[attr], self.attrs[attr], self.level, self.souls);
        true
    }

    /// Every attribute at its cap (99), the soul level raised with them, no souls spent: the
    /// dev key F6. The level reached depends on
    /// the class: a Warrior's is 710, a Sorcerer's 713 (DS1's highest). Returns the levels gained.
    pub fn max_out(&mut self) -> i64 {
        let gained: i64 = self.attrs.iter().map(|&a| MAX_ATTR - a).sum();
        self.attrs = [MAX_ATTR; 8];
        self.level += gained;
        crate::logln!("max level: SL {} (+{gained})", self.level);
        gained
    }

    /// Death: carried souls and humanity drop as a new bloodstain at `pos`; an unrecovered
    /// older bloodstain is lost.
    pub fn die(&mut self, pos: [f32; 3]) {
        if let Some(old) = self.bloodstain.take() {
            crate::logln!("bloodstain lost: {} souls, {} humanity", old.souls, old.humanity);
        }
        if self.souls > 0 || self.humanity > 0 {
            self.bloodstain = Some(Bloodstain { pos, souls: self.souls, humanity: self.humanity });
            crate::logln!("bloodstain at {pos:?}: {} souls, {} humanity", self.souls, self.humanity);
        }
        self.souls = 0;
        self.humanity = 0;
        self.human = false;
    }

    /// The kindling level of bonfire `flag` whose map script registers it at `standard`.
    pub fn kindle_level(&self, flag: i64, standard: i64) -> i64 {
        self.kindled.iter().find(|k| k.0 == flag).map_or(standard, |k| k.1.max(standard))
    }

    /// Kindle (bonfire): human, 1 humanity, +10 levels (5 more Estus), up to 10 without the Rite
    /// of Kindling and 30 with it. Returns the new level.
    pub fn kindle(&mut self, flag: i64, standard: i64, rite: bool) -> Result<i64, KindleError> {
        let now = self.kindle_level(flag, standard);
        if !self.human {
            return Err(KindleError::Hollow);
        }
        if now >= if rite { 30 } else { 10 } {
            return Err(KindleError::Full);
        }
        if self.humanity < 1 {
            return Err(KindleError::NoHumanity);
        }
        self.humanity -= 1;
        let level = now + 10;
        self.kindled.retain(|k| k.0 != flag);
        self.kindled.push((flag, level));
        crate::logln!("kindled bonfire {flag} to {level} ({} humanity left)", self.humanity);
        Ok(level)
    }

    /// Reverse Hollowing (bonfire): one humanity back to human form. False when already human
    /// or without humanity.
    pub fn reverse_hollowing(&mut self) -> bool {
        if self.human || self.humanity < REVERSE_HOLLOWING_COST {
            return false;
        }
        self.humanity -= REVERSE_HOLLOWING_COST;
        self.human = true;
        crate::logln!("reverse hollowing: human again ({} humanity left)", self.humanity);
        true
    }

    pub fn near_bloodstain(&self, pos: [f32; 3]) -> bool {
        self.bloodstain.is_some_and(|b| {
            let d2 = (b.pos[0] - pos[0]).powi(2) + (b.pos[2] - pos[2]).powi(2);
            d2 < BLOODSTAIN_REACH * BLOODSTAIN_REACH && (b.pos[1] - pos[1]).abs() < 2.0
        })
    }

    /// Retrieves the bloodstain if `pos` is within reach. Returns the recovered souls.
    pub fn retrieve(&mut self, pos: [f32; 3]) -> Option<i64> {
        if !self.near_bloodstain(pos) {
            return None;
        }
        let b = self.bloodstain.take()?;
        self.souls += b.souls;
        self.humanity += b.humanity;
        crate::logln!("retrieved bloodstain: {} souls, {} humanity", b.souls, b.humanity);
        Some(b.souls)
    }
}

/// The bonfire's Reverse Hollowing row and its humanity cost.
pub const REVERSE_HOLLOWING: &str = "Reverse Hollowing";
pub const REVERSE_HOLLOWING_COST: i64 = 1;

/// Bonfire level-up menu: one row per attribute, "Reverse Hollowing" while hollow, ACCEPT.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LevelMenu {
    pub sel: usize,
    /// Points added to each attribute but not yet spent (DS1: left/right, then ACCEPT).
    pub pending: [i64; 8],
    /// The open question's highlighted answer (0 OK, 1 CANCEL), and which question it is.
    pub confirm: Option<usize>,
    pub ask: Ask,
}

/// Level Up's questions (menu FMG 78).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ask {
    /// 20020 "Confirm reinforcement": OK spends the pending points.
    #[default]
    Accept,
    /// 20021 "This will cancel reinforcement. Is this OK?" (B): OK leaves, dropping them.
    Leave,
    /// 20022 "Reset reinforcement. Is this OK?" (Y, Initialize): OK drops them.
    Reset,
}

impl Ask {
    pub fn text(self) -> &'static str {
        match self {
            Ask::Accept => "Confirm reinforcement",
            Ask::Leave => "This will cancel reinforcement.\nIs this OK?",
            Ask::Reset => "Reset reinforcement.\nIs this OK?",
        }
    }
}

pub enum MenuResult {
    Open,
    Leveled,
    Closed,
}

impl LevelMenu {
    /// Rows: the attributes, then ACCEPT (DS1's Level Up; Reverse Hollowing is the bonfire
    /// menu's own entry).
    pub fn rows(_p: &Progress) -> usize {
        ATTR_NAMES.len() + 1
    }

    /// Y, DS1's Initialize: with points pending, asks to drop them.
    pub fn initialize(&mut self) {
        if self.confirm.is_none() && self.pending != [0; 8] {
            (self.confirm, self.ask) = (Some(0), Ask::Reset);
        }
    }

    /// `p` with the pending points spent: what ACCEPT would give (level, souls left, the
    /// attributes), or None if they can't be paid.
    pub fn preview(&self, p: &Progress) -> Option<Progress> {
        let mut q = p.clone();
        for (a, &n) in self.pending.iter().enumerate() {
            for _ in 0..n {
                if !q.level_up(a) {
                    return None;
                }
            }
        }
        Some(q)
    }

    /// DS1's Level Up: `nav` -1/+1 moves the selection; on an attribute `side` +1 adds a
    /// pending point if the souls cover it and -1 takes one back. `confirm` asks to spend them
    /// ("Confirm reinforcement": OK gives Leveled) or, on ACCEPT with none, leaves. `cancel`
    /// leaves and drops the pending points.
    pub fn input(&mut self, p: &mut Progress, nav: i32, side: i32, confirm: bool, cancel: bool) -> MenuResult {
        if let Some(c) = self.confirm {
            if cancel || (confirm && c == 1) {
                self.confirm = None;
            } else if confirm && self.ask != Ask::Accept {
                self.confirm = None;
                self.pending = [0; 8];
                return if self.ask == Ask::Leave { MenuResult::Closed } else { MenuResult::Open };
            } else if confirm {
                self.confirm = None;
                let Some(q) = self.preview(p) else { return MenuResult::Open };
                *p = q;
                self.pending = [0; 8];
                return MenuResult::Leveled;
            } else if side != 0 || nav != 0 {
                self.confirm = Some(1 - c);
            }
            return MenuResult::Open;
        }
        if cancel {
            if self.pending != [0; 8] {
                (self.confirm, self.ask) = (Some(0), Ask::Leave);
                return MenuResult::Open;
            }
            return MenuResult::Closed;
        }
        let rows = Self::rows(p);
        self.sel = (self.sel as i32 + nav).rem_euclid(rows as i32) as usize;
        if self.sel < ATTR_NAMES.len() && !confirm {
            let add = side.signum() as i64;
            let old = self.pending[self.sel];
            self.pending[self.sel] = (old + add).max(0);
            if add > 0 && self.preview(p).is_none() {
                self.pending[self.sel] = old;
            }
            return MenuResult::Open;
        }
        if !confirm {
            return MenuResult::Open;
        }
        // A (DS1's Enter) on any row asks to spend the pending points (part 1, 12:57: the
        // cursor still on Dexterity); ACCEPT with none pending leaves.
        if self.pending != [0; 8] {
            (self.confirm, self.ask) = (Some(0), Ask::Accept);
        } else if self.sel == rows - 1 {
            return MenuResult::Closed;
        }
        MenuResult::Open
    }

    pub fn lines(&self, p: &Progress) -> Vec<String> {
        let mut v: Vec<String> = ATTR_NAMES.iter().zip(p.attrs).map(|(n, a)| format!("{n:<13}{a:>3}")).collect();
        v.push("ACCEPT".into());
        v
    }

    pub fn header(p: &Progress) -> String {
        format!("Level {}  Souls {}  Next {}", p.level, p.souls, p.next_cost())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameparam::tests::table;

    #[test]
    fn curves_match_ds1_tables() {
        assert_eq!((max_hp(10), max_hp(11), max_hp(40), max_hp(99), max_hp(0)), (573.0, 594.0, 1325.0, 1900.0, 400.0));
        assert_eq!((max_stamina(10), max_stamina(20), max_stamina(30), max_stamina(40), max_stamina(99)), (91.0, 110.0, 133.0, 160.0, 160.0));
        assert_eq!((level_cost(2), level_cost(12), level_cost(13), level_cost(100), level_cost(200)), (673, 847, 1039, 60265, 302625));
    }

    #[test]
    fn class_levels_up_and_drops_bloodstain() {
        let mut gp = GameParams::default();
        table(&mut gp, "CharaInitParam", &["soulLv", "baseVit", "baseWil", "baseEnd", "baseStr", "baseDex", "baseMag", "baseFai", "baseDurability", "baseHeroPoint"], &[(3000, &[4.0, 11.0, 8.0, 12.0, 13.0, 13.0, 9.0, 9.0, 11.0, 0.0])]);
        let mut p = Progress::from_class(&gp, 3000).unwrap();
        assert_eq!((p.level, p.attrs), (4, [11, 8, 12, 13, 13, 11, 9, 9]));
        assert_eq!(p.max_hp(), 594.0);
        assert!(!p.level_up(VIT), "no souls");
        p.souls = 1000;
        assert!(p.level_up(VIT));
        assert_eq!((p.level, p.attrs[VIT], p.souls), (5, 12, 1000 - 724));
        // Death drops souls; a second death before retrieval loses them.
        p.humanity = 2;
        p.die([1.0, 0.0, 1.0]);
        assert_eq!((p.souls, p.humanity), (0, 0));
        assert!(p.retrieve([5.0, 0.0, 5.0]).is_none());
        assert_eq!(p.retrieve([1.5, 0.2, 1.0]), Some(276));
        assert_eq!((p.souls, p.humanity, p.bloodstain), (276, 2, None));
        p.die([0.0; 3]);
        p.souls = 10;
        p.die([9.0, 0.0, 9.0]);
        assert_eq!(p.bloodstain.map(|b| b.souls), Some(10));
    }

    #[test]
    fn maxing_out_raises_every_attribute_and_the_level_with_them() {
        let mut gp = GameParams::default();
        table(&mut gp, "CharaInitParam", &["soulLv", "baseVit", "baseWil", "baseEnd", "baseStr", "baseDex", "baseMag", "baseFai", "baseDurability", "baseHeroPoint"], &[(3000, &[4.0, 11.0, 8.0, 12.0, 13.0, 13.0, 9.0, 9.0, 11.0, 0.0])]);
        let mut p = Progress::from_class(&gp, 3000).unwrap();
        p.souls = 123;
        assert_eq!(p.max_out(), 706);
        assert_eq!((p.level, p.attrs, p.souls), (710, [MAX_ATTR; 8], 123), "the Warrior's highest level; no souls spent");
        assert_eq!((p.max_hp(), p.max_stamina()), (1900.0, 160.0));
        assert_eq!(p.max_out(), 0, "again: nothing more");
        assert!(!p.level_up(VIT), "capped");
    }

    #[test]
    fn menu_navigates_and_levels() {
        let mut p = Progress { attrs: [10; 8], level: 10, souls: 1200, human: true, ..Default::default() };
        let mut m = LevelMenu::default();
        assert!(matches!(m.input(&mut p, -1, 0, false, false), MenuResult::Open));
        assert_eq!(m.sel, ATTR_NAMES.len(), "up from the top: ACCEPT");
        assert!(matches!(m.input(&mut p, 1, 0, false, false), MenuResult::Open));
        // Right on Endurance: a pending point, nothing spent yet; a second can't be paid.
        assert!(matches!(m.input(&mut p, 2, 1, false, false), MenuResult::Open));
        assert!(matches!(m.input(&mut p, 0, 1, false, false), MenuResult::Open));
        assert_eq!((m.pending[END], p.attrs[END], p.souls), (1, 10, 1200));
        let q = m.preview(&p).unwrap();
        assert_eq!((q.attrs[END], q.level, q.souls), (11, 11, 1200 - 829));
        // Left takes it back, right adds it again; A asks, even from the attribute's row.
        m.input(&mut p, 0, -1, false, false);
        assert_eq!(m.pending[END], 0);
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Open));
        assert_eq!(m.confirm, None, "nothing to spend: A does nothing");
        m.input(&mut p, 0, 1, false, false);
        // CANCEL goes back with the points still pending, OK spends them.
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Open));
        assert_eq!(m.confirm, Some(0));
        m.input(&mut p, 0, 1, false, false);
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Open));
        assert_eq!((m.confirm, m.pending[END], p.attrs[END]), (None, 1, 10));
        m.input(&mut p, 0, 0, true, false);
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Leveled));
        assert_eq!((p.attrs[END], p.level, p.souls, m.pending), (11, 11, 1200 - 829, [0; 8]));
        // B with points pending asks first (FMG 78 20021): CANCEL stays, OK leaves and drops them.
        p.souls += 2000;
        m.sel = END;
        m.input(&mut p, 0, 1, false, false);
        assert!(matches!(m.input(&mut p, 0, 0, false, true), MenuResult::Open));
        assert_eq!((m.confirm, m.ask), (Some(0), Ask::Leave));
        m.input(&mut p, 0, 1, false, false);
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Open));
        assert_eq!((m.confirm, m.pending[END]), (None, 1));
        m.input(&mut p, 0, 0, false, true);
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Closed));
        assert_eq!((m.pending, p.attrs[END]), ([0; 8], 11));
        // Y (Initialize) asks to drop the points and stays.
        m.input(&mut p, 0, 1, false, false);
        m.initialize();
        assert_eq!((m.confirm, m.ask), (Some(0), Ask::Reset));
        assert!(matches!(m.input(&mut p, 0, 0, true, false), MenuResult::Open));
        assert_eq!((m.confirm, m.pending), (None, [0; 8]));
        // With nothing pending, B leaves at once.
        assert!(matches!(m.input(&mut p, 0, 0, false, true), MenuResult::Closed));
        assert_eq!(m.lines(&p).len(), LevelMenu::rows(&p));
    }

    /// Hollow: a "Reverse Hollowing" row before "Leave" spends one humanity for human form;
    /// death hollows again.
    #[test]
    fn reverse_hollowing_at_the_bonfire() {
        let mut p = Progress { attrs: [10; 8], level: 10, humanity: 0, ..Default::default() };
        assert!(!p.human, "a new character is hollow");
        // As DS1, Level Up has no such row: the bonfire menu's own entry does it.
        assert_eq!(LevelMenu::rows(&p), ATTR_NAMES.len() + 1);
        assert!(!p.reverse_hollowing(), "no humanity");
        assert!(!p.human);
        p.humanity = 3;
        assert!(p.reverse_hollowing());
        assert_eq!((p.human, p.humanity), (true, 2));
        assert!(!p.reverse_hollowing(), "already human");
        p.die([0.0; 3]);
        assert!(!p.human);
    }
}
