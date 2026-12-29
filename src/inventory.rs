//! Inventory and item lots: ItemLotParam rolls (weighted entries, consecutive chained rows,
//! pickup flags), the player's item counts, item names from `item.msgbnd` and consumable
//! goods effects (soul items via SpEffectParam `soul`).

use crate::gameparam::GameParams;
use crate::talk::Flags;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKind {
    Weapon,
    Protector,
    Accessory,
    Goods,
}

impl ItemKind {
    /// ItemLotParam `lotItemCategory` (0, 0x10000000, 0x20000000, 0x40000000; -1 = nothing).
    pub fn from_category(c: i64) -> Option<ItemKind> {
        match c {
            0 => Some(ItemKind::Weapon),
            0x1000_0000 => Some(ItemKind::Protector),
            0x2000_0000 => Some(ItemKind::Accessory),
            0x4000_0000 => Some(ItemKind::Goods),
            _ => None,
        }
    }

    /// EMEVD item type (0 weapon, 1 armor, 2 ring, 3 goods).
    pub fn from_event(t: i64) -> Option<ItemKind> {
        [ItemKind::Weapon, ItemKind::Protector, ItemKind::Accessory, ItemKind::Goods].get(usize::try_from(t).ok()?).copied()
    }

    pub fn table(self) -> &'static str {
        match self {
            ItemKind::Weapon => "EquipParamWeapon",
            ItemKind::Protector => "EquipParamProtector",
            ItemKind::Accessory => "EquipParamAccessory",
            ItemKind::Goods => "EquipParamGoods",
        }
    }

    /// Name FMG id in `item.msgbnd`.
    fn fmg(self) -> i32 {
        match self {
            ItemKind::Goods => 10,
            ItemKind::Weapon => 11,
            ItemKind::Protector => 12,
            ItemKind::Accessory => 13,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub kind: ItemKind,
    pub id: i64,
    pub num: u32,
}

/// Small deterministic xorshift RNG for lot rolls.
#[derive(Debug, Clone, Copy)]
pub struct Rng(pub u32);

impl Default for Rng {
    fn default() -> Rng {
        Rng(0x9E37_79B9)
    }
}

impl Rng {
    pub fn next(&mut self) -> u32 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    pub fn below(&mut self, n: u32) -> u32 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }
}

const LOT: &str = "ItemLotParam";

/// One ItemLotParam row: picks one of the 8 entries by `lotItemBasePoint` weight; entries
/// with category -1 / id 0 mean "nothing".
pub fn roll_row(gp: &GameParams, lot: i64, rng: &mut Rng) -> Option<Item> {
    roll_row_luck(gp, lot, rng, 100)
}

/// The 8 entries' weights (x100) at item discovery `discovery`: a "nothing" entry with
/// `enableLuck` weighs 100/discovery as much, so drops come discovery/100 times as often when
/// rare (wikidot's P(item) = ID p(item) / (ID sum p(items) + 100 p(none))).
pub fn lot_weights(gp: &GameParams, lot: i64, discovery: i64) -> Vec<u32> {
    let f = |k: &str, i: usize| gp.int(LOT, lot, &format!("{k}{i:02}")).unwrap_or(0);
    (1..=8)
        .map(|i| {
            let w = f("lotItemBasePoint", i).max(0) as u64 * 100;
            let none = f("lotItemCategory", i) == -1 || f("lotItemId", i) <= 0;
            (if none && f("enableLuck", i) == 1 { w * 100 / discovery.max(1) as u64 } else { w }) as u32
        })
        .collect()
}

/// [`roll_row`] at item discovery `discovery` (100: none; enemy drops use the hero's).
pub fn roll_row_luck(gp: &GameParams, lot: i64, rng: &mut Rng, discovery: i64) -> Option<Item> {
    let f = |k: &str, i: usize| gp.int(LOT, lot, &format!("{k}{i:02}")).unwrap_or(0);
    let weights = lot_weights(gp, lot, discovery);
    let total: u32 = weights.iter().sum();
    if total == 0 {
        return None;
    }
    let mut r = rng.below(total);
    let slot = weights.iter().position(|&w| {
        if r < w {
            true
        } else {
            r -= w;
            false
        }
    })? + 1;
    let kind = ItemKind::from_category(f("lotItemCategory", slot))?;
    let id = f("lotItemId", slot);
    (id > 0).then_some(Item { kind, id, num: f("lotItemNum", slot).max(1) as u32 })
}

/// The goods a CharaInitParam row starts with (`item_01..10` x `itemNum_01..10`): a class's
/// Darksign, spells or key, or a gift row's items (its ring is equipment, see
/// [`crate::equip::Equipment::from_class`]).
pub fn init_goods(gp: &GameParams, row: i64) -> Vec<Item> {
    const T: &str = "CharaInitParam";
    let Some(r) = gp.resolve(T, row) else { return Vec::new() };
    (1..=10)
        .filter_map(|i| {
            let id = gp.int(T, r, &format!("item_{i:02}")).filter(|&id| id > 0)?;
            let num = gp.int(T, r, &format!("itemNum_{i:02}")).unwrap_or(1).max(1);
            Some(Item { kind: ItemKind::Goods, id, num: num as u32 })
        })
        .collect()
}

/// Awards lot `lot` and the consecutive rows chained after it (lot+1, lot+2, ...). Rows whose
/// `getItemFlagId` was set before this pickup are skipped; awarded rows set it afterwards, so
/// rows sharing one flag (an armour set: Thief Mask, Black Leather Armor, Gloves, Boots) all
/// come together.
pub fn award_lot(gp: &GameParams, lot: i64, flags: &mut Flags, rng: &mut Rng) -> Vec<Item> {
    award_lot_luck(gp, lot, flags, rng, 100)
}

/// [`award_lot`] at item discovery `discovery` (an enemy's drop).
pub fn award_lot_luck(gp: &GameParams, lot: i64, flags: &mut Flags, rng: &mut Rng, discovery: i64) -> Vec<Item> {
    let mut out = Vec::new();
    let mut set = Vec::new();
    let mut id = lot;
    while gp.has(LOT, id) && id < lot + 50 {
        let flag = gp.int(LOT, id, "getItemFlagId").unwrap_or(-1);
        if flag <= 0 || !crate::event::flag(flags, flag) {
            out.extend(roll_row_luck(gp, id, rng, discovery));
            if flag > 0 {
                set.push(flag);
            }
        }
        id += 1;
    }
    for f in set {
        flags.insert(f, true);
    }
    out
}

/// Rolls lot `lot` and its chained rows as [`award_lot_luck`] does, leaving `flags` alone: each
/// item comes with its row's `getItemFlagId` (0 or less: none), to set when it is picked up.
/// An enemy's drop lies on the ground until then.
pub fn roll_lot(gp: &GameParams, lot: i64, flags: &Flags, rng: &mut Rng, discovery: i64) -> Vec<(Item, i64)> {
    let mut out = Vec::new();
    let mut id = lot;
    while gp.has(LOT, id) && id < lot + 50 {
        let flag = gp.int(LOT, id, "getItemFlagId").unwrap_or(-1);
        if flag <= 0 || !crate::event::flag(flags, flag) {
            out.extend(roll_row_luck(gp, id, rng, discovery).map(|i| (i, flag)));
        }
        id += 1;
    }
    out
}

/// True if any row of the lot chain can still be picked up (its flag is unset).
pub fn lot_available(gp: &GameParams, lot: i64, flags: &Flags) -> bool {
    let mut id = lot;
    while gp.has(LOT, id) && id < lot + 50 {
        let flag = gp.int(LOT, id, "getItemFlagId").unwrap_or(-1);
        if flag <= 0 || !crate::event::flag(flags, flag) {
            return true;
        }
        id += 1;
    }
    false
}

/// Inventory categories in DS1's menu order (its tab icons: bottle, ore, key, scroll, sword and
/// shield, arrows, helm, ring).
pub const CATEGORIES: [&str; 8] = ["Items", "Materials", "Keys", "Spells", "Weapons", "Ammo", "Armor", "Rings"];

/// Index into [`CATEGORIES`]. Goods by EquipParamGoods `goodsType` once the params are loaded
/// (1 key items: the keys, and the embers and the Peculiar Doll among them, as DS1 sorts
/// them; 2 materials; 5 spells), else by id range: consumables, upgrade materials (1000s),
/// keys (2000s) and spells (3000-5999). Weapons and shields share a tab; arrows and bolts
/// are weapons 2000000-2199999.
pub fn category(kind: ItemKind, id: i64) -> usize {
    if let Some(t) = (kind == ItemKind::Goods).then(|| SORT_IDS.get().and_then(|s| s.goods_type.get(&id))).flatten() {
        return match t {
            1 => 2,
            2 => 1,
            5 => 3,
            _ => 0,
        };
    }
    match kind {
        ItemKind::Goods => match id {
            1000..=1999 => 1,
            2000..=2999 => 2,
            3000..=5999 => 3,
            _ => 0,
        },
        ItemKind::Weapon if (2_000_000..2_200_000).contains(&id) => 5,
        ItemKind::Weapon => 4,
        ItemKind::Protector => 6,
        ItemKind::Accessory => 7,
    }
}

/// The item tables' `sortId`, by (kind, id): DS1's order within a tab (part 3 at 59:56: Estus
/// 4, Orange Guidance Soapstone 17, White Sign Soapstone 18, Cracked Red Eye Orb 22, the souls
/// 65-68, Humanity 101, Rubbish 106, Copper Coin 107, Darksign 110; by id the Darksign would
/// come second), and the goods' `goodsType` ([`category`]). Filled once by
/// [`GameParams::load`]; without it items sort by id and goods take tabs by id range.
static SORT_IDS: std::sync::OnceLock<SortTable> = std::sync::OnceLock::new();

struct SortTable {
    sort: HashMap<(ItemKind, i64), i64>,
    goods_type: HashMap<i64, i64>,
}

pub fn set_sort_ids(gp: &GameParams) {
    let tables = [(ItemKind::Goods, "EquipParamGoods"), (ItemKind::Weapon, "EquipParamWeapon"), (ItemKind::Protector, "EquipParamProtector"), (ItemKind::Accessory, "EquipParamAccessory")];
    let mut sort = HashMap::new();
    for (kind, t) in tables {
        for id in gp.ids(t) {
            if let Some(s) = gp.int(t, id, "sortId") {
                sort.insert((kind, id), s);
            }
        }
    }
    let goods_type = gp.ids("EquipParamGoods").into_iter().filter_map(|id| Some((id, gp.int("EquipParamGoods", id, "goodsType")?))).collect();
    if !sort.is_empty() {
        let _ = SORT_IDS.set(SortTable { sort, goods_type });
    }
}

/// Where DS1 lists an item: its tab, then its `sortId` (a reinforced or infused weapon's
/// row, else its base row's), then the id.
pub fn sort_key(kind: ItemKind, id: i64) -> (usize, i64, i64) {
    let s = SORT_IDS.get().and_then(|m| [id, id - id % 100, id - id % 1000].iter().find_map(|i| m.sort.get(&(kind, *i)).copied()));
    (category(kind, id), s.unwrap_or(id), id)
}

/// Whether DS1 lets the hero drop `it`: goods by EquipParamGoods `isDrop` (not keys, the
/// Estus Flask, soapstones nor the Darksign); weapons, armour and rings have no such field.
/// [?] Equipped ones are kept back here (DS1's rule for them unseen).
pub fn droppable(gp: &GameParams, it: Item) -> bool {
    match it.kind {
        ItemKind::Goods => gp.int("EquipParamGoods", it.id, "isDrop") == Some(1),
        _ => true,
    }
}

/// The player's items in DS1's menu order: by tab, then [`sort_key`], unless Change Order
/// moved one ([`Inventory::move_within`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inventory {
    pub items: Vec<Item>,
}

impl Inventory {
    /// An inventory holding `items` (e.g. from a save), sorted and merged like [`Inventory::add`].
    /// Id 0 entries (empty class slots that older builds handed out as items) are dropped.
    pub fn from_items(items: Vec<Item>) -> Inventory {
        let mut inv = Inventory::default();
        for it in items.into_iter().filter(|it| it.id > 0) {
            inv.add(it);
        }
        inv
    }

    pub fn add(&mut self, it: Item) {
        match self.items.iter_mut().find(|x| x.kind == it.kind && x.id == it.id) {
            Some(x) => x.num = x.num.saturating_add(it.num),
            None => {
                let key = |x: &Item| sort_key(x.kind, x.id);
                let at = self.items.partition_point(|x| key(x) <= key(&it));
                self.items.insert(at, it);
            }
        }
    }

    /// Change Order: moves item `i` one place up (`dir` -1) or down (1) within its tab;
    /// returns where it is now (unmoved at the tab's ends).
    pub fn move_within(&mut self, i: usize, dir: i32) -> usize {
        let Some(it) = self.items.get(i) else { return i };
        let j = i as i64 + dir.signum() as i64;
        let same = |k: i64| usize::try_from(k).ok().and_then(|k| self.items.get(k)).is_some_and(|x| category(x.kind, x.id) == category(it.kind, it.id));
        if dir == 0 || !same(j) {
            return i;
        }
        self.items.swap(i, j as usize);
        j as usize
    }

    /// Reset Order: DS1's own order again ([`sort_key`]).
    pub fn reset_order(&mut self) {
        self.items.sort_by_key(|x| sort_key(x.kind, x.id));
    }

    pub fn count(&self, kind: ItemKind, id: i64) -> u32 {
        self.items.iter().find(|x| x.kind == kind && x.id == id).map_or(0, |x| x.num)
    }

    /// Removes `num` items (fewer if not owned); returns how many were removed.
    pub fn remove(&mut self, kind: ItemKind, id: i64, num: u32) -> u32 {
        let Some(i) = self.items.iter().position(|x| x.kind == kind && x.id == id) else { return 0 };
        let n = num.min(self.items[i].num);
        self.items[i].num -= n;
        if self.items[i].num == 0 {
            self.items.remove(i);
        }
        n
    }
}

/// `item.msgbnd` FMG with boss/NPC names (boss health bar titles: 2232 Asylum Demon...).
const NPC_NAMES_FMG: i32 = 18;

/// The Artorias of the Abyss text sits in `menu.msgbnd`, in tables that mirror `item.msgbnd`'s.
/// Pairs are (DLC table, base table): names 111/115/117/113/118, boss names 119, short info
/// 110/114/116/112, descriptions 100/106/108/109.
const DLC_TABLES: [(i32, i32); 14] = [
    (111, 10),
    (115, 11),
    (117, 12),
    (113, 13),
    (118, 14),
    (119, NPC_NAMES_FMG),
    (110, 20),
    (114, 21),
    (116, 22),
    (112, 23),
    (100, 24),
    (106, 25),
    (108, 26),
    (109, 27),
];

/// One of every weapon, shield, catalyst, talisman and bow at +0, and 99 of every arrow and
/// bolt: the testing kit (`--giveall`, dev key F4).
/// - Only base rows count: ids in thousands.
/// - A row counts only if it has a name and a type line of its own. That leaves out the
///   placeholders, e.g. 199000, and the NPCs' bare "Arrow" 2099000.
pub fn every_weapon(params: &crate::gameparam::GameParams, names: &ItemNames) -> Vec<Item> {
    let named = |id: i64| names.has(ItemKind::Weapon, id) && names.info(ItemKind::Weapon, id).is_some();
    let num = |id: i64| if category(ItemKind::Weapon, id) == 5 { 99 } else { 1 };
    let ids = params.ids("EquipParamWeapon").into_iter().filter(|&id| id % 1000 == 0 && named(id));
    ids.map(|id| Item { kind: ItemKind::Weapon, id, num: num(id) }).collect()
}

/// EquipParamGoods `goodsType`: what [`every_item`] gives.
const GOODS_NORMAL: i64 = 0;
const GOODS_MATERIAL: i64 = 2;
const GOODS_SPELL: i64 = 5;

/// The whole testing kit (`--giveall`, dev key F4): [`every_weapon`], one of every armour piece
/// (+0, from 10000 on: below are hair styles) and ring, and the goods:
/// - every consumable (`goodsType` 0) and upgrade material (2) at its full stack (`maxNum`);
/// - one of every spell (5).
///
/// Left out: key items (`goodsType` 1: keys, embers, the Peculiar Doll), which scripts check,
/// and the Estus Flask's rows (200-215), which the hero's own flask stands for.
pub fn every_item(params: &crate::gameparam::GameParams, names: &ItemNames) -> Vec<Item> {
    let mut kit = every_weapon(params, names);
    let ids = |t: &str| params.ids(t).into_iter();
    kit.extend(ids("EquipParamProtector").filter(|&id| id >= 10000 && id % 1000 == 0 && names.has(ItemKind::Protector, id)).map(|id| Item { kind: ItemKind::Protector, id, num: 1 }));
    kit.extend(ids("EquipParamAccessory").filter(|&id| names.has(ItemKind::Accessory, id)).map(|id| Item { kind: ItemKind::Accessory, id, num: 1 }));
    for id in ids("EquipParamGoods").filter(|&id| names.has(ItemKind::Goods, id) && names.info(ItemKind::Goods, id).is_some() && !(200..=215).contains(&id)) {
        let max = params.int("EquipParamGoods", id, "maxNum").unwrap_or(1).clamp(1, 999) as u32;
        let num = match params.int("EquipParamGoods", id, "goodsType") {
            Some(GOODS_NORMAL | GOODS_MATERIAL) => max,
            Some(GOODS_SPELL) => 1,
            _ => continue,
        };
        kit.push(Item { kind: ItemKind::Goods, id, num });
    }
    kit
}

/// Item names (English) from `item.msgbnd`.
#[derive(Debug, Clone, Default)]
pub struct ItemNames {
    tables: HashMap<i32, HashMap<i32, String>>,
}

impl ItemNames {
    pub fn load(vfs: &crate::vfs::Vfs) -> ItemNames {
        let mut n = ItemNames::default();
        match crate::character::read_bnd(vfs, "/msg/ENGLISH/item.msgbnd.dcx") {
            Ok(files) => {
                // 10-14 names, 20-23 short info, 24-27 descriptions (+14 from the name table).
                for f in files.iter().filter(|f| (10..=14).contains(&f.id) || (20..=27).contains(&f.id) || f.id == NPC_NAMES_FMG) {
                    if let Ok(m) = crate::fmg::parse(&f.data) {
                        n.tables.insert(f.id, m.entries.into_iter().collect());
                    }
                }
            }
            Err(e) => crate::logln!("item names: {e}"),
        }
        // The DLC's items, only where the base tables have nothing. Without these, DLC weapons
        // showed as "Weapon 9012000".
        match crate::character::read_bnd(vfs, "/msg/ENGLISH/menu.msgbnd.dcx") {
            Ok(files) => {
                for f in &files {
                    let Some(&(_, base)) = DLC_TABLES.iter().find(|t| t.0 == f.id) else { continue };
                    let Ok(m) = crate::fmg::parse(&f.data) else { continue };
                    let t = n.tables.entry(base).or_default();
                    for (id, s) in m.entries.into_iter().filter(|e| !e.1.trim().is_empty()) {
                        if t.get(&id).is_none_or(|b| b.trim().is_empty()) {
                            t.insert(id, s);
                        }
                    }
                }
            }
            Err(e) => crate::logln!("DLC item names: {e}"),
        }
        n
    }

    /// Whether `id` has a name of its own (not only through its base item).
    pub fn has(&self, kind: ItemKind, id: i64) -> bool {
        self.tables.get(&kind.fmg()).and_then(|t| t.get(&(id as i32))).is_some_and(|s| !s.trim().is_empty())
    }

    /// Boss/NPC display name (EMEVD DisplayBossHealthBar nameId).
    pub fn npc(&self, id: i64) -> Option<&str> {
        self.tables.get(&NPC_NAMES_FMG)?.get(&(id as i32)).map(String::as_str).filter(|s| !s.is_empty())
    }

    pub fn insert(&mut self, kind: ItemKind, id: i64, name: &str) {
        self.tables.entry(kind.fmg()).or_default().insert(id as i32, name.into());
    }

    /// Text of `kind`'s FMG `fmg` for `id`, or for the base item of an upgraded one.
    fn text(&self, fmg: i32, kind: ItemKind, id: i64) -> Option<&str> {
        let t = self.tables.get(&fmg)?;
        let step = if kind == ItemKind::Weapon { 100 } else { 1000 };
        let ids: &[i64] = if matches!(kind, ItemKind::Weapon | ItemKind::Protector) { &[id, id - id % step] } else { &[id] };
        ids.iter().find_map(|&i| t.get(&(i as i32))).map(|s| s.trim()).filter(|s| !s.is_empty())
    }

    /// The item's menu description (FMG 24-27), e.g. the Estus Flask's lore text.
    pub fn caption(&self, kind: ItemKind, id: i64) -> Option<&str> {
        self.text(kind.fmg() + 14, kind, id)
    }

    /// Short info line (FMG 20-23): the weapon type ("Straight Sword") or a goods summary.
    pub fn info(&self, kind: ItemKind, id: i64) -> Option<&str> {
        self.text(kind.fmg() + 10, kind, id)
    }

    /// Name of an item; upgraded weapons/armor fall back to their base id (+N suffix).
    /// A spell's own name (FMG 14: "Fireball"), as the HUD's spell slot shows it; the goods
    /// name ("Pyromancy: Fireball") otherwise.
    pub fn spell_name(&self, id: i64) -> String {
        match self.tables.get(&14).and_then(|t| t.get(&(id as i32))).filter(|s| !s.is_empty()) {
            Some(s) => s.clone(),
            None => self.name(ItemKind::Goods, id),
        }
    }

    pub fn name(&self, kind: ItemKind, id: i64) -> String {
        let t = self.tables.get(&kind.fmg());
        let get = |i: i64| t.and_then(|t| t.get(&(i as i32))).filter(|s| !s.is_empty());
        if let Some(s) = get(id) {
            return s.clone();
        }
        let step = if kind == ItemKind::Weapon { 100 } else { 1000 };
        if matches!(kind, ItemKind::Weapon | ItemKind::Protector) {
            if let Some(s) = get(id - id % step) {
                return format!("{s}+{}", id % step);
            }
        }
        format!("{kind:?} {id}")
    }
}

/// "Name xN" lines for a pickup message.
pub fn describe(names: &ItemNames, items: &[Item]) -> String {
    items
        .iter()
        .map(|it| if it.num > 1 { format!("{} x{}", names.name(it.kind, it.id), it.num) } else { names.name(it.kind, it.id) })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What using a goods item does.
#[derive(Debug, Clone, PartialEq)]
pub enum GoodsUse {
    /// Grants souls (SpEffectParam `soul`, e.g. Soul of a Lost Undead: 200).
    Souls(i64),
    /// Restores HP (SpEffectParam `changeHpPoint`).
    Heal(f32),
    /// Adds soft humanity (Humanity goods 500 / Twin Humanities 501).
    Humanity(i64),
    /// Applies lasting SpEffects or cures to the user (Green Blossom, mosses, Divine
    /// Blessing, Elizabeth's Mushroom...).
    Effects(Vec<i64>),
    None,
}

pub fn goods_use(gp: &GameParams, id: i64) -> GoodsUse {
    const G: &str = "EquipParamGoods";
    if !gp.has(G, id) {
        return GoodsUse::None;
    }
    match id {
        500 => return GoodsUse::Humanity(1),
        501 => return GoodsUse::Humanity(2),
        _ => {}
    }
    let fx = goods_effects(gp, id);
    let s = |sp: i64, k: &str| gp.int("SpEffectParam", sp, k).unwrap_or(0);
    if let Some(n) = fx.iter().map(|&sp| s(sp, "soul")).find(|&n| n > 0) {
        GoodsUse::Souls(n)
    } else if fx.iter().any(|&sp| crate::speffect::Def::load(gp, sp).is_some_and(|d| d.timed_or_cure() || d.hp_rate != 0.0)) {
        GoodsUse::Effects(fx)
    } else if let Some(h) = fx.iter().map(|&sp| -s(sp, "changeHpPoint")).find(|&h| h > 0) {
        // changeHpPoint is negative for heals.
        GoodsUse::Heal(h as f32)
    } else {
        GoodsUse::None
    }
}

/// SpEffects a goods item applies to its user. EquipParamGoods refCategory 1 names a Bullet
/// whose chain (HitBulletID) carries `spEffectIDForShooter` effects (mosses 270-272 ->
/// Bullet 170.. -> SpEffect 3050/3051..., Divine Blessing); otherwise refId is the SpEffect.
pub fn goods_effects(gp: &GameParams, id: i64) -> Vec<i64> {
    const G: &str = "EquipParamGoods";
    let r = gp.int(G, id, "refId").unwrap_or(-1);
    if gp.int(G, id, "refCategory") != Some(1) {
        return if r > 0 && gp.has("SpEffectParam", r) { vec![r] } else { Vec::new() };
    }
    let mut v = Vec::new();
    let mut b = r;
    for _ in 0..8 {
        if b < 0 || !gp.has("Bullet", b) {
            break;
        }
        let s = gp.int("Bullet", b, "spEffectIDForShooter").unwrap_or(-1);
        if s > 0 && gp.has("SpEffectParam", s) && !v.contains(&s) {
            v.push(s);
        }
        b = gp.int("Bullet", b, "HitBulletID").unwrap_or(-1);
    }
    v
}

/// One ShopLineupParam row offered by a merchant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShopRow {
    pub row: i64,
    pub item: Item,
    /// Price in souls.
    pub price: i64,
    /// Limited stock: `sellQuantity` items, sold out once `eventFlag` is set (-1 = unlimited).
    pub stock: i64,
    pub flag: i64,
}

impl ShopRow {
    pub fn sold_out(&self, flags: &Flags) -> bool {
        self.stock > 0 && self.flag > 0 && flags.get(&self.flag).copied().unwrap_or(false)
    }
}

/// The ShopLineupParam rows `first..=last` (ESD `c1_22(first, last)`): equipType 0-3 =
/// weapon/armour/ring/goods, `value` = price.
pub fn shop_rows(gp: &GameParams, first: i64, last: i64) -> Vec<ShopRow> {
    const T: &str = "ShopLineupParam";
    gp.ids(T)
        .into_iter()
        .filter(|id| (first..=last).contains(id))
        .filter_map(|row| {
            let kind = ItemKind::from_event(gp.int(T, row, "equipType")?)?;
            let id = gp.int(T, row, "equipId").filter(|&i| i >= 0)?;
            Some(ShopRow { row, item: Item { kind, id, num: 1 }, price: gp.int(T, row, "value").unwrap_or(0).max(0), stock: gp.int(T, row, "sellQuantity").unwrap_or(-1), flag: gp.int(T, row, "eventFlag").unwrap_or(-1) })
        })
        .collect()
}

/// Why a purchase failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyError {
    NotEnoughSouls,
    SoldOut,
}

/// Buys `n` of `row`: pays souls, adds the items, counts them against a limited stock
/// (`bought`, this row's tally so far) and sets its `eventFlag` once the stock is gone.
pub fn buy(row: &ShopRow, n: i64, souls: &mut i64, inv: &mut Inventory, flags: &mut Flags, bought: &mut i64) -> Result<(), BuyError> {
    let n = n.max(1);
    if row.sold_out(flags) || row.stock > 0 && *bought + n > row.stock {
        return Err(BuyError::SoldOut);
    }
    if *souls < row.price * n {
        return Err(BuyError::NotEnoughSouls);
    }
    *souls -= row.price * n;
    inv.add(Item { num: n as u32, ..row.item });
    if row.stock > 0 {
        *bought += n;
        if *bought >= row.stock && row.flag > 0 {
            flags.insert(row.flag, true);
        }
    }
    Ok(())
}

/// The purchase number's digits in "Purchase for N souls?" (part 3, 24:32 and 24:52): goods
/// two ("01", an Orange Guidance Soapstone), arrows and bolts three ("001" .. "175" Wooden
/// Arrows); None for weapons, armour and rings, bought one at a time with no number (24:45,
/// a Short Bow).
pub fn shop_digits(item: Item) -> Option<usize> {
    match item.kind {
        ItemKind::Goods => Some(2),
        ItemKind::Weapon if category(item.kind, item.id) == 5 => Some(3),
        _ => None,
    }
}

/// The most of `row` one purchase can take: what `souls` cover, what's left of a limited
/// stock (`bought` of it gone), and room in the stack (EquipParamGoods `maxNum`, arrows and
/// bolts 999, less the `held`). DS1 offered 175 Wooden Arrows for 525 souls at 3. 1 for the
/// items bought singly; 0 when the souls fall short.
/// [?] A full stack: DS1's choice there wasn't seen; ours still offers one.
pub fn shop_max(gp: &GameParams, row: &ShopRow, souls: i64, held: u32, bought: i64) -> i64 {
    let afford = if row.price > 0 { souls / row.price } else { 999 };
    let Some(digits) = shop_digits(row.item) else { return afford.min(1) };
    let left = if row.stock > 0 { (row.stock - bought).max(0) } else { i64::MAX };
    let cap = match row.item.kind {
        ItemKind::Goods => gp.int("EquipParamGoods", row.item.id, "maxNum").unwrap_or(99).clamp(1, 999),
        _ => 999,
    };
    let room = (cap - held as i64).max(1);
    afford.min(left).min(room).min(10i64.pow(digits as u32) - 1)
}

/// Whether a goods item is consumed on use (EquipParamGoods `isConsume`).
/// A goods item the hero uses with its own clip ([`crate::actor::USE_CLIPS`]): what it does
/// when the clip's TAE 65 comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoodsAction {
    /// Thrown (`goodsUseAnim` 2 or 3, `refCategory` 1): BulletParam `refId` (Throwing Knife
    /// 100, Firebomb 110 bursting into 111).
    Throw(i64),
    /// Back to the last bonfire rested at (SpEffect `refId` with `stateInfo` 16: the Homeward
    /// Bone's 3220, the Darksign's 3226). `lose`: the souls and humanity carried are gone for
    /// good (3226's `heroPointDamage`; its text "Lose humanity and souls, and return to
    /// bonfire"; fextralife: no bloodstain, the old one stays, a human isn't hollowed).
    Warp { lose: bool },
}

/// [`GoodsAction`] of goods `id` with its `goodsUseAnim`; None for the rest (used at once).
pub fn goods_action(gp: &GameParams, id: i64) -> Option<(i64, GoodsAction)> {
    const G: &str = "EquipParamGoods";
    let (anim, cat, r) = (gp.int(G, id, "goodsUseAnim")?, gp.int(G, id, "refCategory")?, gp.int(G, id, "refId")?);
    let sp = |k: &str| gp.int("SpEffectParam", r, k).unwrap_or(0);
    match (anim, cat) {
        (2 | 3, 1) if gp.has("Bullet", r) => Some((anim, GoodsAction::Throw(r))),
        (_, 2) if sp("stateInfo") == 16 => Some((anim, GoodsAction::Warp { lose: sp("heroPointDamage") > 0 })),
        _ => None,
    }
}

pub fn consumable(gp: &GameParams, id: i64) -> bool {
    gp.int("EquipParamGoods", id, "isConsume") == Some(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameparam::tests::table;

    #[test]
    fn inventory_lists_items_in_ds1_category_order() {
        let mut inv = Inventory::default();
        let it = |kind, id| Item { kind, id, num: 1 };
        for (k, id) in [(ItemKind::Accessory, 100), (ItemKind::Weapon, 2000000), (ItemKind::Weapon, 1450000), (ItemKind::Goods, 2010), (ItemKind::Weapon, 201000), (ItemKind::Goods, 1000), (ItemKind::Protector, 210000), (ItemKind::Goods, 3000), (ItemKind::Goods, 380), (ItemKind::Goods, 201)] {
            inv.add(it(k, id));
        }
        inv.add(it(ItemKind::Goods, 380));
        let order: Vec<i64> = inv.items.iter().map(|x| x.id).collect();
        assert_eq!(order, [201, 380, 1000, 2010, 3000, 201000, 1450000, 2000000, 210000, 100]);
        assert_eq!(inv.count(ItemKind::Goods, 380), 2);
        let cats: Vec<usize> = inv.items.iter().map(|x| category(x.kind, x.id)).collect();
        assert_eq!(cats, [0, 0, 1, 2, 3, 4, 4, 5, 6, 7], "shields share the weapons tab");
        // A save written in pickup order loads sorted.
        let mut old = inv.items.clone();
        old.reverse();
        assert_eq!(Inventory::from_items(old), inv);
    }

    #[test]
    fn descriptions_fall_back_to_the_base_item() {
        let mut n = ItemNames::default();
        n.tables.entry(25).or_default().insert(201000, "Weapon type: Straight Sword".into());
        n.tables.entry(26).or_default().insert(210000, "\nA sturdy helm".into());
        n.tables.entry(21).or_default().insert(201000, "Straight Sword".into());
        assert_eq!(n.caption(ItemKind::Weapon, 201005), Some("Weapon type: Straight Sword"));
        assert_eq!(n.caption(ItemKind::Protector, 210003), Some("A sturdy helm"), "leading newline trimmed");
        assert_eq!(n.info(ItemKind::Weapon, 201000), Some("Straight Sword"));
        assert_eq!(n.caption(ItemKind::Goods, 201), None);
    }

    fn params() -> GameParams {
        let mut gp = GameParams::default();
        let cols = ["lotItemId01", "lotItemCategory01", "lotItemBasePoint01", "lotItemNum01", "lotItemId02", "lotItemCategory02", "lotItemBasePoint02", "lotItemNum02", "getItemFlagId"];
        table(
            &mut gp,
            LOT,
            &cols,
            &[
                (1080, &[2012.0, 1073741824.0, 100.0, 1.0, 0.0, 0.0, 0.0, 0.0, 8080.0]),
                (1081, &[201.0, 1073741824.0, 100.0, 5.0, 0.0, 0.0, 0.0, 0.0, 8081.0]),
                // An armour set: three rows sharing flag 8090.
                (1090, &[10000.0, 268435456.0, 100.0, 1.0, 0.0, 0.0, 0.0, 0.0, 8090.0]),
                (1091, &[10100.0, 268435456.0, 100.0, 1.0, 0.0, 0.0, 0.0, 0.0, 8090.0]),
                (1092, &[10200.0, 268435456.0, 100.0, 1.0, 0.0, 0.0, 0.0, 0.0, 8090.0]),
                // Hollow drop: 98% nothing, 2% weapon 203000.
                (25000000, &[0.0, -1.0, 98.0, 0.0, 203000.0, 0.0, 2.0, 1.0, -1.0]),
            ],
        );
        table(&mut gp, "EquipParamGoods", &["refId", "isConsume"], &[(400, &[3270.0, 1.0]), (240, &[3200.0, 1.0]), (260, &[3240.0, 1.0]), (270, &[1302.0, 1.0])]);
        // 3240: Green Blossom-like stamina regen buff (40 s); 1302: Purple Moss poison cure.
        table(
            &mut gp,
            "SpEffectParam",
            &["soul", "changeHpPoint", "effectEndurance", "staminaRecoverChangeSpeed", "poizonAttackPower"],
            &[(3270, &[200.0, 0.0, 0.0, 0.0, 0.0]), (3200, &[0.0, -300.0, 0.0, 0.0, 0.0]), (3240, &[0.0, 0.0, 40.0, 20.0, 0.0]), (1302, &[0.0, 0.0, 0.0, 0.0, -99999.0])],
        );
        gp
    }

    #[test]
    fn shop_lists_buys_and_sells_out_limited_stock() {
        let mut gp = GameParams::default();
        table(
            &mut gp,
            "ShopLineupParam",
            &["equipId", "value", "equipType", "eventFlag", "sellQuantity"],
            &[(1100, &[106.0, 100.0, 3.0, 11017020.0, 1.0]), (1102, &[290.0, 10.0, 3.0, -1.0, -1.0]), (1107, &[100000.0, 300.0, 0.0, -1.0, -1.0]), (1200, &[1.0, 1.0, 3.0, -1.0, -1.0])],
        );
        let rows = shop_rows(&gp, 1100, 1199);
        assert_eq!(rows.iter().map(|r| r.row).collect::<Vec<_>>(), [1100, 1102, 1107]);
        assert_eq!(rows[2].item, Item { kind: ItemKind::Weapon, id: 100000, num: 1 });
        let (mut souls, mut inv, mut flags, mut b) = (150, Inventory::default(), Flags::new(), 0);
        assert_eq!(buy(&rows[2], 1, &mut souls, &mut inv, &mut flags, &mut b), Err(BuyError::NotEnoughSouls));
        assert_eq!(buy(&rows[0], 1, &mut souls, &mut inv, &mut flags, &mut b), Ok(()));
        assert_eq!((souls, inv.count(ItemKind::Goods, 106), b), (50, 1, 1));
        assert!(rows[0].sold_out(&flags) && flags[&11017020]);
        souls = 1000;
        assert_eq!(buy(&rows[0], 1, &mut souls, &mut inv, &mut flags, &mut b), Err(BuyError::SoldOut));
        let mut b = 0;
        for _ in 0..3 {
            buy(&rows[1], 1, &mut souls, &mut inv, &mut flags, &mut b).unwrap();
        }
        assert_eq!((souls, inv.count(ItemKind::Goods, 290), b), (970, 3, 0), "unlimited stock, no tally");
        assert_eq!(buy(&rows[1], 7, &mut souls, &mut inv, &mut flags, &mut b), Ok(()));
        assert_eq!((souls, inv.count(ItemKind::Goods, 290)), (900, 10), "seven at once");
        assert_eq!(buy(&rows[1], 91, &mut souls, &mut inv, &mut flags, &mut b), Err(BuyError::NotEnoughSouls));
        assert_eq!((souls, inv.count(ItemKind::Goods, 290)), (900, 10), "all or nothing");
    }

    /// A stock of four (ShopLineupParam 1207's kind): bought in two goes, it runs out on the
    /// fourth and sets its flag then, not before. The number offered (DS1's "Purchase for N
    /// souls?"): the souls, the stock left and the stack's room.
    #[test]
    fn limited_stock_counts_down_and_the_purchase_number_fits_souls_stock_and_stack() {
        let mut gp = GameParams::default();
        table(&mut gp, "ShopLineupParam", &["equipId", "value", "equipType", "eventFlag", "sellQuantity"], &[(1207, &[312.0, 100.0, 3.0, 11017190.0, 4.0]), (1300, &[2000000.0, 3.0, 0.0, -1.0, -1.0]), (1301, &[100000.0, 300.0, 0.0, -1.0, -1.0])]);
        table(&mut gp, "EquipParamGoods", &["maxNum"], &[(312, &[99.0])]);
        let rows = shop_rows(&gp, 1200, 1399);
        let (mut souls, mut inv, mut flags, mut b) = (1000, Inventory::default(), Flags::new(), 0);
        assert_eq!(shop_max(&gp, &rows[0], souls, 0, b), 4, "the stock of four");
        assert_eq!(buy(&rows[0], 3, &mut souls, &mut inv, &mut flags, &mut b), Ok(()));
        assert_eq!((b, rows[0].sold_out(&flags), shop_max(&gp, &rows[0], souls, 3, b)), (3, false, 1), "one left");
        assert_eq!(buy(&rows[0], 2, &mut souls, &mut inv, &mut flags, &mut b), Err(BuyError::SoldOut), "only one left");
        assert_eq!(buy(&rows[0], 1, &mut souls, &mut inv, &mut flags, &mut b), Ok(()));
        assert!(rows[0].sold_out(&flags) && flags[&11017190]);
        assert_eq!((souls, inv.count(ItemKind::Goods, 312)), (600, 4));
        // Wooden Arrows at 3 with 525 souls: 175 (part 3, 24:52); a stack's room caps goods.
        assert_eq!((shop_max(&gp, &rows[1], 525, 0, 0), shop_digits(rows[1].item)), (175, Some(3)));
        assert_eq!(shop_max(&gp, &rows[1], 525, 990, 0), 9, "999 arrows at most");
        assert_eq!(shop_max(&gp, &rows[0], 100_000, 95, 0), 4, "the stock binds first");
        let mut free = rows[0].clone();
        free.stock = -1;
        assert_eq!(shop_max(&gp, &free, 100_000, 97, 0), 2, "99 at most");
        assert_eq!(shop_digits(rows[0].item), Some(2));
        // A dagger: one at a time, no number; none without the souls.
        assert_eq!((shop_max(&gp, &rows[2], 5000, 0, 0), shop_digits(rows[2].item)), (1, None));
        assert_eq!(shop_max(&gp, &rows[2], 299, 0, 0), 0);
    }

    #[test]
    fn chained_lot_awards_once() {
        let gp = params();
        let mut flags = Flags::new();
        let mut rng = Rng::default();
        assert!(lot_available(&gp, 1080, &flags));
        let got = award_lot(&gp, 1080, &mut flags, &mut rng);
        assert_eq!(got, vec![Item { kind: ItemKind::Goods, id: 2012, num: 1 }, Item { kind: ItemKind::Goods, id: 201, num: 5 }]);
        assert!(flags[&8080] && flags[&8081]);
        assert!(!lot_available(&gp, 1080, &flags));
        assert!(award_lot(&gp, 1080, &mut flags, &mut rng).is_empty());
    }

    /// Rows sharing one flag are one pickup: the whole set comes at once.
    #[test]
    fn a_set_sharing_one_flag_is_given_whole() {
        let gp = params();
        let (mut flags, mut rng) = (Flags::new(), Rng::default());
        let got = award_lot(&gp, 1090, &mut flags, &mut rng);
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [10000, 10100, 10200]);
        assert!(flags[&8090] && award_lot(&gp, 1090, &mut flags, &mut rng).is_empty());
    }

    #[test]
    fn weighted_drop_rate() {
        let gp = params();
        let mut rng = Rng(12345);
        let drops = (0..10000).filter(|_| roll_row(&gp, 25000000, &mut rng).is_some()).count();
        assert!((120..300).contains(&drops), "{drops}");
        assert_eq!(roll_row(&gp, 25000000, &mut Rng(1)).map(|i| i.kind).unwrap_or(ItemKind::Weapon), ItemKind::Weapon);
    }

    #[test]
    fn inventory_counts_and_goods_use() {
        let gp = params();
        let mut inv = Inventory::default();
        inv.add(Item { kind: ItemKind::Goods, id: 400, num: 1 });
        inv.add(Item { kind: ItemKind::Goods, id: 400, num: 2 });
        assert_eq!(inv.count(ItemKind::Goods, 400), 3);
        assert_eq!(inv.remove(ItemKind::Goods, 400, 5), 3);
        assert!(inv.items.is_empty());
        assert_eq!(goods_use(&gp, 400), GoodsUse::Souls(200));
        assert_eq!(goods_use(&gp, 240), GoodsUse::Heal(300.0));
        assert_eq!(goods_use(&gp, 260), GoodsUse::Effects(vec![3240]), "timed buff");
        assert_eq!(goods_use(&gp, 270), GoodsUse::Effects(vec![1302]), "cure");
        assert!(consumable(&gp, 400));
        // Bullet goods: the chain's shooter effects.
        let mut gp = gp;
        table(&mut gp, "EquipParamGoods", &["refId", "isConsume", "refCategory"], &[(271, &[170.0, 1.0, 1.0])]);
        table(&mut gp, "Bullet", &["spEffectIDForShooter", "HitBulletID"], &[(170, &[3050.0, 171.0]), (171, &[1302.0, -1.0])]);
        table(&mut gp, "SpEffectParam", &["poizonAttackPower"], &[(3050, &[0.0]), (1302, &[-99999.0])]);
        assert_eq!(goods_effects(&gp, 271), [3050, 1302]);
        assert_eq!(goods_use(&gp, 271), GoodsUse::Effects(vec![3050, 1302]));
        let mut names = ItemNames::default();
        names.insert(ItemKind::Weapon, 201000, "Longsword");
        assert_eq!((names.name(ItemKind::Weapon, 201000), names.name(ItemKind::Weapon, 201005)), ("Longsword".to_string(), "Longsword+5".to_string()));
        assert_eq!(ItemKind::from_event(3), Some(ItemKind::Goods));
    }
}
