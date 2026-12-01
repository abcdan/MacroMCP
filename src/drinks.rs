use super::*;
use std::collections::BTreeMap;

#[derive(serde::Serialize, Deserialize, schemars::JsonSchema)]
pub struct Drink {
    /// Reuse this key when retrying the same log operation.
    pub request_id: Option<String>,
    /// Local diary date, YYYY-MM-DD.
    pub date: String,
    /// Name of the beverage, for example water or coffee.
    pub drink: String,
    /// Consumed volume in milliliters.
    pub volume_ml: f64,
    pub label: Option<DrinkLabel>,
    /// Optional cached product barcode, as an alternative to label.
    pub barcode: Option<String>,
    /// Actual weight consumed, required for labels measured per 100 g.
    pub grams: Option<f64>,
    pub meal: Option<meals::Meal>,
}

#[derive(serde::Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrinkLabel {
    Per100ml(nutrition::Nutrition),
    Per100g(nutrition::Nutrition),
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS drinks(
        id INTEGER PRIMARY KEY AUTOINCREMENT, date TEXT NOT NULL, drink TEXT NOT NULL,
        volume_ml REAL NOT NULL CHECK(volume_ml>0));
        CREATE INDEX IF NOT EXISTS drinks_date ON drinks(date);
        CREATE TABLE IF NOT EXISTS drink_entries(drink_id INTEGER PRIMARY KEY REFERENCES drinks(id) ON DELETE CASCADE,
        entry_id INTEGER UNIQUE NOT NULL REFERENCES entries(id) ON DELETE CASCADE,label TEXT NOT NULL);
        CREATE TRIGGER IF NOT EXISTS delete_linked_drink AFTER DELETE ON drink_entries BEGIN
        DELETE FROM drinks WHERE id=OLD.drink_id; DELETE FROM entries WHERE id=OLD.entry_id; END;",
    )?;
    Ok(())
}

impl MacroLog {
    pub fn record_drink(&self, tx: &Connection, d: Drink) -> Result<Value> {
        date(&d.date)?;
        let name = d.drink.trim();
        ensure!(
            !name.is_empty() && name.len() <= 300,
            "Supply a drink name of up to 300 bytes"
        );
        ensure!(
            d.volume_ml.is_finite() && d.volume_ml > 0.0,
            "Supply a positive volume in milliliters"
        );

        tx.execute(
            "INSERT INTO drinks(date,drink,volume_ml) VALUES(?,?,?)",
            params![d.date, name, d.volume_ml],
        )?;
        let id = tx.last_insert_rowid();
        ensure!(
            d.label.is_none() || d.barcode.is_none(),
            "Supply either a barcode or a label"
        );
        let label = if let Some(ref code) = d.barcode {
            let raw: String = tx.query_row(
                "SELECT data FROM effective_products WHERE code=?",
                [code],
                |r| r.get(0),
            )?;
            let item: Value = serde_json::from_str(&raw)?;
            Some(if item["per_100ml"].is_object() {
                DrinkLabel::Per100ml(serde_json::from_value(item["per_100ml"].clone())?)
            } else {
                DrinkLabel::Per100g(serde_json::from_value(item["per_100g"].clone())?)
            })
        } else {
            d.label
        };
        let mut response = json!({"id":id,"date":d.date,"drink":name,"volume_ml":d.volume_ml});
        if let Some(label) = label {
            let (values, quantity) = match &label {
                DrinkLabel::Per100ml(n) => (*n, d.volume_ml),
                DrinkLabel::Per100g(n) => (
                    *n,
                    d.grams.ok_or_else(|| {
                        anyhow::anyhow!(
                            "This label requires actual consumed grams as well as fluid mL"
                        )
                    })?,
                ),
            };
            ensure!(
                values.valid() && quantity.is_finite() && quantity > 0.0,
                "Invalid label or quantity"
            );
            let n = values.scaled(quantity / 100.0)?;
            let entry = self.insert_in(
                tx,
                Entry {
                    date: d.date.clone(),
                    food: format!("{name} ({} mL)", d.volume_ml),
                    meal: d.meal,
                    local_time: None,
                    request_id: None,
                    kcal: n.kcal,
                    protein_g: n.protein_g,
                    carbs_g: n.carbs_g,
                    fat_g: n.fat_g,
                },
            )?;
            diary::remember(tx, &entry, name, d.volume_ml, "mL")?;
            tx.execute(
                "INSERT INTO drink_entries VALUES(?,?,?)",
                params![id, entry["id"].as_i64(), serde_json::to_string(&label)?],
            )?;
            if let Some(code) = &d.barcode {
                diary::remember_barcode(tx, &entry, code)?;
            }
            response["food_entry"] = entry;
        }
        let total: f64 = tx.query_row(
            "SELECT total(volume_ml) FROM drinks WHERE date=?",
            [&d.date],
            |r| r.get(0),
        )?;

        response["daily_total_ml"] = json!(total);
        Ok(response)
    }

    pub fn drinks_in_period(&self, p: Period) -> Result<Value> {
        ensure!(date(&p.start)? <= date(&p.end)?, "End must follow start");
        let c = self.conn()?;
        let mut stmt=c.prepare("SELECT id,date,drink,volume_ml FROM drinks WHERE date BETWEEN ? AND ? ORDER BY date,id")?;
        let mut rows = stmt.query([&p.start, &p.end])?;
        let mut entries = Vec::new();
        let mut daily = BTreeMap::<String, f64>::new();
        while let Some(row) = rows.next()? {
            let day: String = row.get(1)?;
            let ml: f64 = row.get(3)?;
            entries.push(json!({"id":row.get::<_,i64>(0)?,"date":day,"drink":row.get::<_,String>(2)?,"volume_ml":ml}));
            *daily.entry(day).or_default() += ml;
        }
        let total: f64 = daily.values().sum();
        Ok(
            json!({"start":p.start,"end":p.end,"entries":entries,"daily_totals_ml":daily,"total_ml":total}),
        )
    }
}
