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
    /// First diary date for these targets. Defaults to today in the diary timezone.
    pub effective_date: Option<String>,
    /// Set a daily target by metric. Use null to remove it. Omitted metrics keep their targets.
    pub goals: BTreeMap<Metric, Option<f64>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Day {
    /// Diary date in YYYY-MM-DD format.
    pub date: String,
}

pub fn init(c: &Connection, today: &str) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS complete_days(date TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS daily_goals(metric TEXT PRIMARY KEY, target REAL NOT NULL CHECK(target>=0)); CREATE TABLE IF NOT EXISTS goal_history(metric TEXT NOT NULL,day TEXT NOT NULL,target REAL,PRIMARY KEY(metric,day))")?;
    tx.execute(
        "INSERT OR IGNORE INTO goal_history SELECT metric,?,target FROM daily_goals",
        [today],
    )?;
    tx.execute("DELETE FROM daily_goals", [])?;
    tx.commit()?;
    Ok(())
}

fn targets(c: &Connection, day: &str) -> Result<BTreeMap<String, f64>> {
    let mut stmt = c.prepare("SELECT metric,target FROM (SELECT metric,target,row_number() OVER(PARTITION BY metric ORDER BY day DESC) AS position FROM goal_history WHERE day<=?) WHERE position=1 AND target IS NOT NULL")?;
    Ok(stmt
        .query_map([day], |row| Ok((row.get(0)?, row.get(1)?)))?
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
        let day = update.effective_date.unwrap_or_else(|| {
            chrono::Utc::now()
                .with_timezone(&self.timezone)
                .date_naive()
                .to_string()
        });
        date(&day)?;
        for (metric, target) in update.goals {
            if let Some(n) = target {
                ensure!(
                    n.is_finite() && n >= 0.0,
                    "Goals must be finite and nonnegative"
                );
            }
            tx.execute("INSERT INTO goal_history(metric,day,target) VALUES(?,?,?) ON CONFLICT(metric,day) DO UPDATE SET target=excluded.target",params![metric.key(),day,target])?;
        }
        let goals = targets(&tx, &day)?;
        tx.commit()?;
        Ok(json!({"goals":goals,"effective_date":day}))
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
    let goals = targets(c, date)?;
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
