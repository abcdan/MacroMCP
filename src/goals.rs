use super::*;
use std::collections::BTreeMap;

#[derive(Deserialize, schemars::JsonSchema, Ord, PartialOrd, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Kcal,
    ProteinG,
    CarbsG,
    FatG,
    FluidMl,
}

impl Metric {
    fn key(&self) -> &'static str {
        match self {
            Self::Kcal => "kcal",
            Self::ProteinG => "protein_g",
            Self::CarbsG => "carbs_g",
            Self::FatG => "fat_g",
            Self::FluidMl => "fluid_ml",
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Update {
    /// Set a daily target by metric. Use null to remove it. Omitted metrics keep their targets.
    pub goals: BTreeMap<Metric, Option<f64>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Day {
    /// Diary date in YYYY-MM-DD format.
    pub date: String,
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS daily_goals(metric TEXT PRIMARY KEY, target REAL NOT NULL CHECK(target>=0))")?;
    Ok(())
}

fn targets(c: &Connection) -> Result<BTreeMap<String, f64>> {
    let mut stmt = c.prepare("SELECT metric,target FROM daily_goals")?;
    Ok(stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

impl MacroLog {
    pub fn update_goals(&self, update: Update) -> Result<Value> {
        ensure!(
            !update.goals.is_empty(),
            "Supply at least one goal to set or remove"
        );
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        for (metric, target) in update.goals {
            if let Some(n) = target {
                ensure!(
                    n.is_finite() && n >= 0.0,
                    "Goals must be finite and nonnegative"
                );
                tx.execute("INSERT INTO daily_goals(metric,target) VALUES(?,?) ON CONFLICT(metric) DO UPDATE SET target=excluded.target",params![metric.key(),n])?;
            } else {
                tx.execute("DELETE FROM daily_goals WHERE metric=?", [metric.key()])?;
            }
        }
        let goals = targets(&tx)?;
        tx.commit()?;
        Ok(json!({"goals":goals}))
    }
    pub fn read_progress(&self, day: Day) -> Result<Value> {
        date(&day.date)?;
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        progress(&tx, &day.date)
    }
}

pub fn progress(c: &Connection, date: &str) -> Result<Value> {
    let totals: [f64; 5] = c.query_row(
        "SELECT total(kcal),total(protein),total(carbs),total(fat),(SELECT total(volume_ml) FROM drinks WHERE date=?1) FROM entries WHERE date=?1",
        [date],
        |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?,r.get(4)?]),
    )?;
    let goals = targets(c)?;
    let mut consumed = json!({});
    let mut metrics = json!({});
    for (key, total) in ["kcal", "protein_g", "carbs_g", "fat_g", "fluid_ml"]
        .into_iter()
        .zip(totals)
    {
        consumed[key] = json!(total);
        if let Some(&target) = goals.get(key) {
            // Ignore floating-point noise when adding decimal values from product labels.
            let delta = total - target;
            let tolerance = 8.0 * f64::EPSILON * total.max(target);
            let (status, remaining, over) = if delta.abs() <= tolerance {
                ("reached", 0.0, 0.0)
            } else if delta > 0.0 {
                ("over", 0.0, delta)
            } else {
                ("below", -delta, 0.0)
            };
            metrics[key] =
                json!({"target":target,"status":status,"remaining":remaining,"over_by":over});
        }
    }
    Ok(json!({"date":date,"consumed":consumed,"goals":metrics}))
}
