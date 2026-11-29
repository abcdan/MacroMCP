use super::*;
use anyhow::Context;
use rusqlite::OptionalExtension;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Search {
    pub query: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Portion {
    pub barcode: String,
    pub date: String,
    /// Weight eaten in grams.
    pub grams: f64,
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS searches(query TEXT PRIMARY KEY, results TEXT NOT NULL, saved INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS products(code TEXT PRIMARY KEY, data TEXT NOT NULL);")?;
    Ok(())
}

fn normalize(hit: &Value) -> Option<Value> {
    let code = hit["code"].as_str()?;
    let name = hit["product_name_nl"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(hit["product_name"].as_str())?;
    let nl = hit["countries"]
        .as_array()
        .is_some_and(|cs| cs.iter().any(|c| c == "en:netherlands"));
    let n = &hit["nutriments"];
    Some(
        json!({"barcode":code,"name":name,"brands":hit["brands"],"sold_in_nl":nl,
        "per_100g":{"kcal":n["energy-kcal_100g"],"protein_g":n["proteins_100g"],"carbs_g":n["carbohydrates_100g"],"fat_g":n["fat_100g"]}}),
    )
}

impl MacroLog {
    async fn fetch_products(query: &str) -> Result<Vec<Value>> {
        let res = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("MacroMCP/0.1 (https://github.com/abcdan/MacroMCP)")
            .build()?
            .get("https://search.openfoodfacts.org/search")
            .query(&[("q", query), ("langs", "nl"), ("page_size", "15")])
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;
        let mut items: Vec<_> = res["hits"]
            .as_array()
            .context("Unexpected product search response")?
            .iter()
            .filter_map(normalize)
            .collect();
        items.sort_by_key(|i| i["sold_in_nl"] != true);
        items.truncate(15);
        Ok(items)
    }
    pub async fn search(&self, s: Search) -> Result<Value> {
        let key = s
            .query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        ensure!(
            !key.is_empty() && key.len() <= 160,
            "Enter a search term of up to 160 bytes"
        );
        let old = self
            .conn()?
            .query_row(
                "SELECT results, unixepoch()-saved < 86400 FROM searches WHERE query=?",
                [&key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        let cached = |raw: &str, status: &str| -> Result<Value> {
            Ok(
                json!({"source":"Open Food Facts","cache":status,"products":serde_json::from_str::<Value>(raw)?}),
            )
        };
        if let Some((raw, true)) = &old {
            return cached(raw, "fresh");
        }
        let items = match Self::fetch_products(&key).await {
            Ok(items) => items,
            Err(_) if old.is_some() => return cached(&old.unwrap().0, "stale"),
            Err(e) => return Err(e.context("Product search unavailable")),
        };
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        for item in &items {
            tx.execute(
                "INSERT OR REPLACE INTO products(code,data) VALUES(?,?)",
                params![item["barcode"].as_str(), item.to_string()],
            )?;
        }
        let raw = serde_json::to_string(&items)?;
        tx.execute(
            "INSERT OR REPLACE INTO searches(query,results,saved) VALUES(?,?,unixepoch())",
            params![key, raw],
        )?;
        tx.commit()?;
        cached(&raw, "updated")
    }

    pub fn portion(&self, p: Portion) -> Result<Value> {
        ensure!(
            p.grams.is_finite() && p.grams > 0.0,
            "Weight must be positive"
        );
        let raw: String = self
            .conn()?
            .query_row("SELECT data FROM products WHERE code=?", [p.barcode], |r| {
                r.get(0)
            })
            .optional()?
            .context("Search for the product before logging it")?;
        let item: Value = serde_json::from_str(&raw)?;
        let n = |key: &str| -> Result<f64> {
            Ok(item["per_100g"][key].as_f64().with_context(|| {
                format!("Missing {key} on this label. Use log_food with confirmed totals.")
            })? * p.grams
                / 100.0)
        };
        self.insert(Entry {
            date: p.date,
            food: format!(
                "{} ({} g)",
                item["name"].as_str().context("Missing name")?,
                p.grams
            ),
            kcal: n("kcal")?,
            protein_g: n("protein_g")?,
            carbs_g: n("carbs_g")?,
            fat_g: n("fat_g")?,
        })
    }
}
