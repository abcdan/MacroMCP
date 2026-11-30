use super::*;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    Product {
        barcode: String,
        grams: f64,
    },
    Food {
        name: String,
        nutrition: nutrition::Nutrition,
    },
    Drink {
        name: String,
        volume_ml: f64,
        label: Option<drinks::DrinkLabel>,
        grams: Option<f64>,
    },
}
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct Template {
    pub name: String,
    pub meal: meals::Meal,
    /// Named items, such as oats and coffee. Names are used for one-off adjustments.
    pub items: BTreeMap<String, Item>,
}
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct Log {
    pub name: String,
    pub date: String,
    pub request_id: Option<String>,
    /// Optional per-item multiplier. Half the usual oats is {"oats":0.5}. Zero skips an item.
    #[serde(default)]
    pub multipliers: BTreeMap<String, f64>,
}
pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS usual_meals(name TEXT PRIMARY KEY COLLATE NOCASE,body TEXT NOT NULL)")?;
    Ok(())
}
impl MacroLog {
    pub fn save_usual(&self, t: Template) -> Result<Value> {
        ensure!(
            !t.name.trim().is_empty() && t.name.trim() == t.name && !t.items.is_empty(),
            "Supply a name and at least one item"
        );
        for (key, item) in &t.items {
            ensure!(!key.trim().is_empty(), "Supply a key for each item");
            let valid = match item {
                Item::Product { barcode, grams } => {
                    !barcode.trim().is_empty() && grams.is_finite() && *grams > 0.0
                }
                Item::Food { name, nutrition } => {
                    !name.trim().is_empty() && name.len() <= 300 && nutrition.valid()
                }
                Item::Drink {
                    name,
                    volume_ml,
                    label,
                    grams,
                } => {
                    !name.trim().is_empty()
                        && name.len() <= 300
                        && volume_ml.is_finite()
                        && *volume_ml > 0.0
                        && match label {
                            Some(drinks::DrinkLabel::Per100g(n)) => {
                                n.valid() && grams.is_some_and(|g| g.is_finite() && g > 0.0)
                            }
                            Some(drinks::DrinkLabel::Per100ml(n)) => n.valid(),
                            None => true,
                        }
                }
            };
            ensure!(valid, "Invalid quantity, name or nutrition for {key}");
        }
        self.conn()?.execute("INSERT INTO usual_meals VALUES(?,?) ON CONFLICT(name) DO UPDATE SET body=excluded.body",params![t.name,serde_json::to_string(&t)?])?;
        Ok(json!({"saved":t.name}))
    }
    pub fn usuals(&self) -> Result<Value> {
        let c = self.conn()?;
        let mut q = c.prepare("SELECT body FROM usual_meals ORDER BY name")?;
        let mut rows = q.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(serde_json::from_str::<Value>(&row.get::<_, String>(0)?)?)
        }
        Ok(json!(out))
    }
    pub fn log_usual(&self, c: &Connection, input: Log) -> Result<Value> {
        date(&input.date)?;
        let raw: String = c.query_row(
            "SELECT body FROM usual_meals WHERE name=?",
            [&input.name],
            |r| r.get(0),
        )?;
        let t: Template = serde_json::from_str(&raw)?;
        for (key, factor) in &input.multipliers {
            ensure!(
                t.items.contains_key(key) && factor.is_finite() && *factor >= 0.0,
                "Invalid multiplier or unknown item: {key}"
            );
        }
        let mut results = BTreeMap::new();
        for (key, item) in t.items {
            let factor = input.multipliers.get(&key).copied().unwrap_or(1.0);
            if factor == 0.0 {
                continue;
            }
            let date = input.date.clone();
            let meal = Some(t.meal.clone());
            let response = match item {
                Item::Product { barcode, grams } => self.portion(
                    c,
                    Portion {
                        barcode,
                        grams: grams * factor,
                        date,
                        meal,
                        local_time: None,
                        request_id: None,
                    },
                )?,
                Item::Food { name, nutrition } => {
                    let n = nutrition.scaled(factor)?;
                    self.insert_in(
                        c,
                        Entry {
                            food: name,
                            date,
                            meal,
                            local_time: None,
                            request_id: None,
                            kcal: n.kcal,
                            protein_g: n.protein_g,
                            carbs_g: n.carbs_g,
                            fat_g: n.fat_g,
                        },
                    )?
                }
                Item::Drink {
                    name,
                    volume_ml,
                    label,
                    grams,
                } => self.record_drink(
                    c,
                    drinks::Drink {
                        drink: name,
                        date,
                        meal,
                        volume_ml: volume_ml * factor,
                        grams: grams.map(|g| g * factor),
                        label,
                        barcode: None,
                        request_id: None,
                    },
                )?,
            };
            results.insert(key, response);
        }
        ensure!(!results.is_empty(), "Choose at least one item to log");
        Ok(json!({"items":results,"daily_progress":goals::progress(c,&input.date)?}))
    }
}
