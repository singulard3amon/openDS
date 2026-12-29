//! GameParam access: every table from `GameParam.parambnd` decoded with its PARAMDEF.
use crate::param::{self, Param, ParamDef, Value};
use crate::vfs::Vfs;
use crate::Result;
use std::collections::HashMap;

pub struct Table {
    pub param: Param,
    index: HashMap<i32, usize>,
}

#[derive(Default)]
pub struct GameParams {
    defs: HashMap<String, ParamDef>,
    tables: HashMap<String, Table>,
}

impl GameParams {
    pub fn load(vfs: &Vfs) -> Result<GameParams> {
        let defs: Vec<ParamDef> = crate::character::read_bnd(vfs, crate::drawparam::PARAMDEF_BND)?.into_iter().filter_map(|f| param::parse_def(&f.data).ok()).collect();
        let mut gp = GameParams::default();
        for d in defs {
            gp.defs.insert(d.param_type.clone(), d);
        }
        for f in crate::character::read_bnd(vfs, "/param/GameParam/GameParam.parambnd.dcx")? {
            let stem = f.name.rsplit(['\\', '/']).next().unwrap_or(&f.name).trim_end_matches(".param").to_string();
            match param::parse(&f.data) {
                Ok(p) => gp.insert(&stem, p),
                Err(e) => crate::logln!("GameParam {stem}: {e}"),
            }
        }
        crate::logln!("GameParams: {} tables", gp.tables.len());
        crate::inventory::set_sort_ids(&gp);
        Ok(gp)
    }

    /// Adds a table under `name` (file stem, e.g. "NpcParam").
    pub fn insert(&mut self, name: &str, p: Param) {
        let index = p.rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        self.tables.insert(name.to_string(), Table { param: p, index });
    }

    pub fn insert_def(&mut self, d: ParamDef) {
        self.defs.insert(d.param_type.clone(), d);
    }

    pub fn has(&self, table: &str, id: i64) -> bool {
        self.tables.get(table).is_some_and(|t| i32::try_from(id).is_ok_and(|id| t.index.contains_key(&id)))
    }

    pub fn get(&self, table: &str, id: i64, field: &str) -> Option<Value> {
        let t = self.tables.get(table)?;
        let row = &t.param.rows[*t.index.get(&i32::try_from(id).ok()?)?];
        let d = self.defs.get(&t.param.param_type)?;
        d.read(&row.data, d.field(field)?, 0)
    }

    pub fn int(&self, table: &str, id: i64, field: &str) -> Option<i64> {
        self.get(table, id, field).map(Value::as_i64)
    }

    pub fn float(&self, table: &str, id: i64, field: &str) -> Option<f32> {
        self.get(table, id, field).map(Value::as_f32)
    }

    /// Existing row for `id`, falling back to the base item of upgraded equipment
    /// (206003 -> 206000) or the base variant (250001 -> 250000).
    pub fn resolve(&self, table: &str, id: i64) -> Option<i64> {
        if id < 0 {
            return None;
        }
        [id, id - id % 100, id - id % 1000, id - id % 10000].into_iter().find(|&i| self.has(table, i))
    }

    /// Loaded table names, sorted.
    pub fn table_names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.tables.keys().map(String::as_str).collect();
        v.sort_unstable();
        v
    }

    /// Row ids of a table in file order (empty if the table is missing).
    pub fn ids(&self, table: &str) -> Vec<i64> {
        self.tables.get(table).map_or(Vec::new(), |t| t.param.rows.iter().map(|r| r.id as i64).collect())
    }

    /// Row name stored in the param file (often empty in DS1).
    pub fn row_name(&self, table: &str, id: i64) -> Option<&str> {
        let t = self.tables.get(table)?;
        Some(&t.param.rows[*t.index.get(&i32::try_from(id).ok()?)?].name)
    }

    /// Field names of a table's PARAMDEF (empty if the table or its def is missing).
    pub fn fields(&self, table: &str) -> Vec<&str> {
        self.tables.get(table).and_then(|t| self.defs.get(&t.param.param_type)).map_or(Vec::new(), |d| d.fields.iter().map(|f| f.name.as_str()).collect())
    }

    /// Every readable field of a row (first element of array fields), in PARAMDEF order.
    pub fn row(&self, table: &str, id: i64) -> Vec<(&str, Value)> {
        self.fields(table).into_iter().filter_map(|f| Some((f, self.get(table, id, f)?))).collect()
    }

    /// HP restored by a filled Estus Flask +`level` (goods 201 + 2*level -> SpEffect
    /// `changeHpPoint`, negative = heal).
    pub fn estus_heal(&self, level: i64) -> Option<f32> {
        let sp = self.int("EquipParamGoods", 201 + 2 * level, "refId").filter(|&r| r >= 0)?;
        let hp = -self.int("SpEffectParam", sp, "changeHpPoint")?;
        (hp > 0).then_some(hp as f32)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::param::{FieldDef, Row, Ty};

    /// A table of f32 fields with the given rows of values.
    pub fn table(gp: &mut GameParams, name: &str, fields: &[&str], rows: &[(i32, &[f32])]) {
        let def = ParamDef {
            param_type: format!("{name}_ST"),
            fields: fields
                .iter()
                .enumerate()
                .map(|(i, f)| FieldDef { name: f.to_string(), display: String::new(), ty: Ty::F32, offset: i * 4, bits: None, count: 1, default: 0.0 })
                .collect(),
            row_size: fields.len() * 4,
        };
        let rows = rows.iter().map(|(id, v)| Row { id: *id, name: String::new(), data: v.iter().flat_map(|x| x.to_le_bytes()).collect() }).collect();
        gp.insert(name, Param { param_type: def.param_type.clone(), rows, row_size: def.row_size });
        gp.insert_def(def);
    }

    #[test]
    fn lookup_and_upgrade_fallback() {
        let mut gp = GameParams::default();
        table(&mut gp, "EquipParamWeapon", &["equipModelId", "attackBasePhysics"], &[(206000, &[231.0, 82.0])]);
        assert_eq!(gp.int("EquipParamWeapon", 206000, "equipModelId"), Some(231));
        assert_eq!(gp.float("EquipParamWeapon", 206000, "attackBasePhysics"), Some(82.0));
        assert_eq!(gp.int("EquipParamWeapon", 206003, "equipModelId"), None);
        assert_eq!(gp.resolve("EquipParamWeapon", 206003), Some(206000));
        assert_eq!(gp.resolve("EquipParamWeapon", 999999), None);
        assert_eq!(gp.resolve("EquipParamWeapon", -1), None);
        assert_eq!(gp.int("Missing", 1, "x"), None);
        assert_eq!(gp.table_names(), ["EquipParamWeapon"]);
        assert_eq!(gp.ids("EquipParamWeapon"), [206000]);
        assert_eq!(gp.fields("EquipParamWeapon"), ["equipModelId", "attackBasePhysics"]);
        assert_eq!(gp.row("EquipParamWeapon", 206000), [("equipModelId", Value::Float(231.0)), ("attackBasePhysics", Value::Float(82.0))]);
        assert!(gp.row("EquipParamWeapon", 1).is_empty() && gp.ids("Missing").is_empty());
    }
}
