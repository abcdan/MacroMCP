use super::*;
use serde::Serialize;

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct Schedule {
    pub recipe_id: i64,
    pub date: String,
    pub meal: meals::Meal,
    pub servings: f64,
    pub request_id: Option<String>,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct Move {
    pub plan_id: i64,
    pub date: String,
    pub meal: meals::Meal,
    pub servings: f64,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct PlanId {
    pub plan_id: i64,
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS planned_meals(id INTEGER PRIMARY KEY,recipe_id INTEGER NOT NULL,revision INTEGER NOT NULL,body TEXT NOT NULL,preview TEXT NOT NULL,date TEXT NOT NULL,meal TEXT,servings REAL NOT NULL,cancelled INTEGER NOT NULL DEFAULT 0,entry_id INTEGER UNIQUE REFERENCES entries(id) ON DELETE SET NULL);
 CREATE INDEX IF NOT EXISTS plan_dates ON planned_meals(date); CREATE TRIGGER IF NOT EXISTS clear_plan_receipts AFTER UPDATE OF entry_id ON planned_meals WHEN OLD.entry_id IS NOT NULL AND NEW.entry_id IS NULL BEGIN DELETE FROM write_receipts WHERE json_extract(response,'$.plan_id')=NEW.id AND json_extract(response,'$.logged')=1; END;")?;
    Ok(())
}
fn validate(day: &str, servings: f64) -> Result<()> {
    date(day)?;
    ensure!(
        servings.is_finite() && servings > 0.0,
        "Supply positive servings"
    );
    Ok(())
}
impl MacroLog {
    pub fn schedule(&self, c: &Connection, p: Schedule) -> Result<Value> {
        validate(&p.date, p.servings)?;
        let (body, revision): (String, i64) = c.query_row(
            "SELECT body,revision FROM recipes WHERE id=?",
            [p.recipe_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let preview = nutrition::preview(c, p.recipe_id)?;
        c.execute("INSERT INTO planned_meals(recipe_id,revision,body,preview,date,meal,servings) VALUES(?,?,?,?,?,?,?)",params![p.recipe_id,revision,body,serde_json::to_string(&preview)?,p.date,p.meal.label(),p.servings])?;
        Ok(json!({"plan_id":c.last_insert_rowid(),"revision":revision,"status":"pending"}))
    }
    pub fn move_plan(&self, p: Move) -> Result<Value> {
        validate(&p.date, p.servings)?;
        ensure!(self.conn()?.execute("UPDATE planned_meals SET date=?,meal=?,servings=? WHERE id=? AND cancelled=0 AND entry_id IS NULL",params![p.date,p.meal.label(),p.servings,p.plan_id])?==1,"Pending plan not found");
        Ok(json!({"plan_id":p.plan_id,"status":"pending"}))
    }
    pub fn cancel_plan(&self, p: PlanId) -> Result<Value> {
        ensure!(
            self.conn()?.execute(
                "UPDATE planned_meals SET cancelled=1 WHERE id=? AND entry_id IS NULL",
                [p.plan_id]
            )? == 1,
            "Unlogged plan not found"
        );
        Ok(json!({"plan_id":p.plan_id,"status":"cancelled"}))
    }
    pub fn plans(&self, p: Period) -> Result<Value> {
        ensure!(date(&p.start)? <= date(&p.end)?, "End must follow start");
        let c = self.conn()?;
        let mut q=c.prepare("SELECT id,recipe_id,revision,json_extract(body,'$.title'),date,meal,servings,CASE WHEN cancelled THEN 'cancelled' WHEN entry_id IS NULL THEN 'pending' ELSE 'logged' END,entry_id FROM planned_meals WHERE date BETWEEN ? AND ? ORDER BY date,id")?;
        let rows=q.query_map([p.start,p.end],|r|Ok(json!({"plan_id":r.get::<_,i64>(0)?,"recipe_id":r.get::<_,i64>(1)?,"revision":r.get::<_,i64>(2)?,"title":r.get::<_,String>(3)?,"date":r.get::<_,String>(4)?,"meal":r.get::<_,Option<String>>(5)?,"servings":r.get::<_,f64>(6)?,"status":r.get::<_,String>(7)?,"entry_id":r.get::<_,Option<i64>>(8)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!(rows))
    }
}

#[derive(Serialize, Deserialize, schemars::JsonSchema)]
pub struct LogPlan {
    pub plan_id: i64,
    pub actual_servings: Option<f64>,
    pub request_id: Option<String>,
}
impl MacroLog {
    pub fn record_plan(&self, c: &Connection, p: LogPlan) -> Result<Value> {
        let (day, meal, servings, preview, cancelled, entry): (
            String,
            Option<String>,
            f64,
            String,
            bool,
            Option<i64>,
        ) = c.query_row(
            "SELECT date,meal,servings,preview,cancelled,entry_id FROM planned_meals WHERE id=?",
            [p.plan_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;
        ensure!(!cancelled, "Plan was cancelled");
        if let Some(id) = entry {
            return Ok(json!({"logged":true,"id":id,"plan_id":p.plan_id}));
        }
        let servings = p.actual_servings.unwrap_or(servings);
        validate(&day, servings)?;
        let preview = serde_json::from_str(&preview)?;
        let meal = serde_json::from_value(json!(meal.as_deref().unwrap_or("unlabeled")))?;
        let mut out = self.insert_servings(c, preview, servings, day, Some(meal), None)?;
        if out["logged"] == true {
            c.execute(
                "UPDATE planned_meals SET entry_id=? WHERE id=?",
                params![out["id"].as_i64(), p.plan_id],
            )?;
            out["plan_id"] = json!(p.plan_id);
        }
        Ok(out)
    }
}
