use super::*;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Meal {
    Breakfast,
    Lunch,
    Dinner,
    Snack,
    Unlabeled,
}

impl Meal {
    pub fn label(&self) -> Option<&'static str> {
        match self {
            Self::Breakfast => Some("breakfast"),
            Self::Lunch => Some("lunch"),
            Self::Dinner => Some("dinner"),
            Self::Snack => Some("snack"),
            Self::Unlabeled => None,
        }
    }
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct LabelEntry {
    pub id: i64,
    pub meal: Meal,
}

pub fn init(mut c: Connection) -> Result<()> {
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('entries') WHERE name='meal')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        tx.execute("ALTER TABLE entries ADD COLUMN meal TEXT CHECK(meal IN ('breakfast','lunch','dinner','snack'))",[])?;
    }
    tx.commit()?;
    Ok(())
}
impl MacroLog {
    pub fn label_entry(&self, input: LabelEntry) -> Result<Value> {
        let label = input.meal.label();
        ensure!(
            self.conn()?.execute(
                "UPDATE entries SET meal=? WHERE id=?",
                params![label, input.id]
            )? == 1,
            "Food entry not found"
        );
        Ok(json!({"id":input.id,"meal":label}))
    }

    pub fn meal_summary(&self, p: Period) -> Result<Value> {
        ensure!(date(&p.start)? <= date(&p.end)?, "End must follow start");
        let c = self.conn()?;
        let mut stmt=c.prepare("SELECT coalesce(meal,'unlabeled'),count(*),total(kcal),total(protein),total(carbs),total(fat)
            FROM entries WHERE date BETWEEN ? AND ? GROUP BY meal ORDER BY CASE meal WHEN 'breakfast' THEN 1 WHEN 'lunch' THEN 2 WHEN 'dinner' THEN 3 WHEN 'snack' THEN 4 ELSE 5 END")?;
        let meals = stmt
            .query_map([&p.start, &p.end], |r| {
                Ok(json!({
                    "meal":r.get::<_,String>(0)?, "entries":r.get::<_,i64>(1)?,
                    "kcal":r.get::<_,f64>(2)?, "protein_g":r.get::<_,f64>(3)?,
                    "carbs_g":r.get::<_,f64>(4)?, "fat_g":r.get::<_,f64>(5)?
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"start":p.start,"end":p.end,"meals":meals}))
    }
}
