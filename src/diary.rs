use super::*;
use nutrition::Nutrition;
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS write_receipts(key TEXT PRIMARY KEY,fingerprint TEXT NOT NULL,response TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS entry_barcodes(entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,barcode TEXT NOT NULL); CREATE TABLE IF NOT EXISTS entry_portions(entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,name TEXT NOT NULL,unit TEXT NOT NULL,amount REAL NOT NULL);")?;
    Ok(())
}

impl MacroLog {
    pub fn write<T: serde::Serialize>(
        &self,
        action: &str,
        input: T,
        apply: impl FnOnce(&Self, &Connection, T) -> Result<Value>,
    ) -> Result<Value> {
        let payload = serde_json::to_value(&input)?;
        let key = payload["request_id"].as_str();
        let fingerprint = hex::encode(Sha256::digest(format!("{action}:{payload}")));
        let mut c = self.conn()?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(key) = key {
            ensure!(
                !key.trim().is_empty() && key.len() <= 128,
                "Use a nonempty request_id of at most 128 bytes"
            );
            let prior: Option<(String, String)> = tx
                .query_row(
                    "SELECT fingerprint,response FROM write_receipts WHERE key=?",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((hash, response)) = prior {
                ensure!(
                    hash == fingerprint,
                    "request_id already used for a different request"
                );
                return Ok(serde_json::from_str(&response)?);
            }
        }
        let result = apply(self, &tx, input)?;
        if let Some(key) = key
            && result["logged"] != false
        {
            tx.execute(
                "INSERT INTO write_receipts VALUES(?,?,?)",
                params![key, fingerprint, result.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(result)
    }
}
pub fn remember(c: &Connection, result: &Value, name: &str, amount: f64, unit: &str) -> Result<()> {
    c.execute(
        "INSERT INTO entry_portions VALUES(?,?,?,?)",
        params![result["id"].as_i64(), name, unit, amount],
    )?;
    Ok(())
}
#[derive(Deserialize, serde::Serialize, schemars::JsonSchema)]
pub struct Correction {
    pub id: i64,
    /// Correct the quantity of a measured entry in its original unit (grams or servings).
    pub amount: Option<f64>,
    /// Replace all four portion totals for an entry, including older manual entries.
    pub nutrition: Option<Nutrition>,
    pub request_id: Option<String>,
}
impl MacroLog {
    pub fn correct(&self, c: &Connection, input: Correction) -> Result<Value> {
        ensure!(
            input.amount.is_some() ^ input.nutrition.is_some(),
            "Specify either amount or nutrition"
        );
        let (day, mut name, old): (String, String, Nutrition) = c.query_row(
            "SELECT date,food,kcal,protein,carbs,fat FROM entries WHERE id=?",
            [input.id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    Nutrition {
                        kcal: r.get(2)?,
                        protein_g: r.get(3)?,
                        carbs_g: r.get(4)?,
                        fat_g: r.get(5)?,
                    },
                ))
            },
        )?;
        let n = if let Some(amount) = input.amount {
            ensure!(
                amount.is_finite() && amount > 0.0,
                "Quantity must be positive"
            );
            let portion: Option<(String, String, f64)> = c
                .query_row(
                    "SELECT name,unit,amount FROM entry_portions WHERE entry_id=?",
                    [input.id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let (base, unit, previous) = portion.ok_or_else(|| {
                anyhow::anyhow!("No recorded quantity. Supply corrected nutrition totals.")
            })?;
            name = format!("{base} ({amount} {unit})");
            c.execute(
                "UPDATE entry_portions SET amount=? WHERE entry_id=?",
                params![amount, input.id],
            )?;
            c.execute("UPDATE drinks SET volume_ml=? WHERE id=(SELECT drink_id FROM drink_entries WHERE entry_id=?)",params![amount,input.id])?;
            old.scaled(amount / previous)?
        } else {
            input.nutrition.unwrap()
        };
        ensure!(n.valid(), "Invalid nutrition");
        c.execute(
            "UPDATE entries SET food=?,kcal=?,protein=?,carbs=?,fat=? WHERE id=?",
            params![name, n.kcal, n.protein_g, n.carbs_g, n.fat_g, input.id],
        )?;
        Ok(
            json!({"id":input.id,"food":name,"nutrition":n,"daily_progress":goals::progress(c,&day)?}),
        )
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Recent {
    pub meal: Option<meals::Meal>,
    pub limit: Option<u32>,
}
pub fn remember_barcode(c: &Connection, entry: &Value, code: &str) -> Result<()> {
    c.execute(
        "INSERT INTO entry_barcodes VALUES(?,?)",
        params![entry["id"].as_i64(), code],
    )?;
    Ok(())
}
impl MacroLog {
    pub fn recent(&self, p: Recent) -> Result<Value> {
        let limit = p.limit.unwrap_or(20);
        ensure!((1..=100).contains(&limit), "Limit must be 1 to 100");
        let c = self.conn()?;
        let mut stmt=c.prepare("WITH ranked AS (
 SELECT b.barcode,p.name,p.amount,p.unit,e.date,e.id,
 count(*) OVER(PARTITION BY b.barcode) AS uses,
 row_number() OVER(PARTITION BY b.barcode ORDER BY e.date DESC,e.id DESC) AS position
 FROM entry_barcodes b JOIN entries e ON e.id=b.entry_id JOIN entry_portions p USING(entry_id)
 WHERE ?1 OR e.meal IS ?2)
 SELECT barcode,name,amount,unit,date,uses FROM ranked WHERE position=1 ORDER BY date DESC,id DESC LIMIT ?3")?;
        let rows=stmt.query_map(params![p.meal.is_none(),p.meal.as_ref().and_then(meals::Meal::label),limit],|r|Ok(json!({"barcode":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"amount":r.get::<_,f64>(2)?,"unit":r.get::<_,String>(3)?,"date":r.get::<_,String>(4)?,"count":r.get::<_,i64>(5)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!(rows))
    }
}
