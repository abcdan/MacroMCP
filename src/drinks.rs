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
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS drinks(
        id INTEGER PRIMARY KEY AUTOINCREMENT, date TEXT NOT NULL, drink TEXT NOT NULL,
        volume_ml REAL NOT NULL CHECK(volume_ml>0));
        CREATE INDEX IF NOT EXISTS drinks_date ON drinks(date);",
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
        let total: f64 = tx.query_row(
            "SELECT total(volume_ml) FROM drinks WHERE date=?",
            [&d.date],
            |r| r.get(0),
        )?;

        Ok(
            json!({"id":id,"date":d.date,"drink":name,"volume_ml":d.volume_ml,"daily_total_ml":total}),
        )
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
