use super::*;
use anyhow::Context;
use futures_util::{StreamExt, stream};
use rusqlite::OptionalExtension;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Search {
    pub query: String,
}

#[derive(serde::Serialize, Deserialize, schemars::JsonSchema)]
pub struct Portion {
    /// Reuse this key when retrying the same log operation.
    pub request_id: Option<String>,
    pub barcode: String,
    pub meal: Option<meals::Meal>,
    /// Local time eaten (HH:MM), when known.
    pub local_time: Option<String>,
    pub date: String,
    /// Weight eaten in grams.
    pub grams: f64,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CountrySetting {
    /// Two-letter country code such as NL, BE or US.
    pub country: String,
}

fn country_tag(code: &str) -> Result<&'static str> {
    include_str!("countries.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find_map(|(key, tag)| (key == code).then_some(tag))
        .context("Unknown product country. Use a two-letter code such as NL or BE.")
}

fn preferred_country(c: &Connection) -> Result<String> {
    if let Some(country) = c
        .query_row(
            "SELECT country FROM product_settings WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()?
    {
        return Ok(country);
    }
    let code = std::env::var("MACROMCP_COUNTRY")
        .unwrap_or_else(|_| "NL".into())
        .trim()
        .to_ascii_uppercase();
    country_tag(&code)?;
    Ok(code)
}

fn sold_in(product: &Value, tag: &str) -> bool {
    product["country_tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|t| t == tag))
        || (tag == "en:netherlands" && product["sold_in_nl"] == true)
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS product_settings(id INTEGER PRIMARY KEY CHECK(id=1),country TEXT NOT NULL); CREATE TABLE IF NOT EXISTS regional_searches(country TEXT NOT NULL,query TEXT NOT NULL,results TEXT NOT NULL,saved INTEGER NOT NULL,PRIMARY KEY(country,query)); CREATE TABLE IF NOT EXISTS searches(query TEXT PRIMARY KEY, results TEXT NOT NULL, saved INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS products(code TEXT PRIMARY KEY, data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS personal_labels(code TEXT PRIMARY KEY,data TEXT NOT NULL); CREATE VIEW IF NOT EXISTS effective_products AS SELECT code,data FROM personal_labels UNION ALL SELECT code,data FROM products WHERE code NOT IN (SELECT code FROM personal_labels);")?;
    let tx = c.unchecked_transaction()?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 3 {
        tx.execute("UPDATE searches SET saved=0", [])?;
        tx.pragma_update(None, "user_version", 3)?;
    }
    tx.commit()?;
    Ok(())
}

fn attribution() -> Value {
    json!({"notice":"Contains data from Open Food Facts, available under the Open Database License (ODbL) 1.0.",
        "source_url":"https://world.openfoodfacts.org/data",
        "license_url":"https://opendatacommons.org/licenses/odbl/1-0/"})
}

fn credit_product(mut product: Value) -> Value {
    if product["label_source"] != "personal" {
        product["attribution"] = attribution();
    }
    product
}

fn normalize(hit: &Value) -> Option<Value> {
    let code = hit["code"].as_str()?;
    let name = hit["product_name_nl"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(hit["product_name"].as_str())?;
    let nl = hit
        .get("countries_tags")
        .unwrap_or(&hit["countries"])
        .as_array()
        .is_some_and(|cs| cs.iter().any(|c| c == "en:netherlands"));
    let n = &hit["nutriments"];
    let basis = if hit["nutrition_data_per"] == "100ml" {
        "per_100ml"
    } else {
        "per_100g"
    };
    Some(
        json!({"barcode":code,"name":name,"brands":hit["brands"],"sold_in_nl":nl,"country_tags":hit.get("countries_tags").unwrap_or(&hit["countries"]),
        (basis):{"kcal":n["energy-kcal_100g"],"protein_g":n["proteins_100g"],"carbs_g":n["carbohydrates_100g"],"fat_g":n["fat_100g"]}}),
    )
}

const LABEL_FIELDS: [(&str, &str); 4] = [
    ("kcal", "energy-kcal_100g"),
    ("protein_g", "proteins_100g"),
    ("carbs_g", "carbohydrates_100g"),
    ("fat_g", "fat_100g"),
];

fn fill_label(item: &mut Value, n: &Value) {
    let basis = if item["per_100ml"].is_object() {
        "per_100ml"
    } else {
        "per_100g"
    };
    for (key, field) in LABEL_FIELDS {
        if item[basis][key].as_f64().is_none()
            && let Some(value) = n[field].as_f64()
        {
            item[basis][key] = json!(value);
        }
    }
}

async fn complete_label(client: &reqwest::Client, mut item: Value) -> (Value, bool) {
    let basis = if item["per_100ml"].is_object() {
        "per_100ml"
    } else {
        "per_100g"
    };
    if LABEL_FIELDS
        .iter()
        .all(|(k, _)| item[basis][*k].is_number())
    {
        return (item, true);
    }
    let code = item["barcode"].as_str().unwrap_or_default();
    if code.is_empty() || !code.bytes().all(|b| b.is_ascii_digit()) {
        return (item, true);
    }
    let url = format!("https://world.openfoodfacts.org/api/v2/product/{code}.json");
    let lookup = async {
        let response = client
            .get(url)
            .query(&[("fields", "code,nutriments,nutrition_data_per")])
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok::<_, reqwest::Error>(None);
        }
        Ok(Some(response.error_for_status()?.json::<Value>().await?))
    }
    .await;
    match lookup {
        Ok(Some(body)) if body["product"]["code"] == code => {
            if body["product"]["nutrition_data_per"] == "100ml" && !item["per_100ml"].is_object() {
                let nutrients = item.as_object_mut().unwrap().remove("per_100g");
                item["per_100ml"] = nutrients.unwrap_or_else(|| json!({}));
            }
            fill_label(&mut item, &body["product"]["nutriments"]);
            (item, true)
        }
        Ok(None) => (item, true),
        _ => (item, false),
    }
}

/// Recognize standalone retailer names without changing ordinary worldwide searches.
fn ah_product_terms(query: &str) -> Option<String> {
    let words: Vec<_> = query.split_whitespace().collect();
    let (start, len) = if let Some(pos) = words.windows(2).position(|w| w == ["albert", "heijn"]) {
        (pos, 2)
    } else {
        (words.iter().position(|w| *w == "ah")?, 1)
    };
    let terms = words[..start]
        .iter()
        .chain(&words[start + len..])
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    (!terms.is_empty()).then_some(terms)
}

async fn search_index(client: &reqwest::Client, query: &str, language: &str) -> Result<Vec<Value>> {
    let res = client
        .get("https://search.openfoodfacts.org/search")
        .query(&[("q", query), ("langs", language), ("page_size", "15")])
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    Ok(res["hits"]
        .as_array()
        .context("Unexpected product search response")?
        .iter()
        .filter_map(normalize)
        .collect())
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Barcode {
    pub barcode: String,
}

impl MacroLog {
    pub fn product_country(&self) -> Result<Value> {
        Ok(json!({"country":preferred_country(&self.conn()?)?}))
    }
    pub fn change_product_country(&self, p: CountrySetting) -> Result<Value> {
        let code = p.country.trim().to_ascii_uppercase();
        country_tag(&code)?;
        self.conn()?.execute("INSERT INTO product_settings(id,country) VALUES(1,?) ON CONFLICT(id) DO UPDATE SET country=excluded.country",[&code])?;
        Ok(json!({"country":code}))
    }
    pub async fn lookup(&self, code: &str) -> Result<Value> {
        if let Some(raw) = self
            .conn()?
            .query_row(
                "SELECT data FROM effective_products WHERE code=?",
                [code],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(credit_product(serde_json::from_str(&raw)?));
        }
        ensure!(
            (4..=18).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit()),
            "Supply a numeric barcode"
        );
        let body=reqwest::Client::builder().timeout(Duration::from_secs(12)).user_agent("MacroMCP/0.1 (https://github.com/abcdan/MacroMCP)").build()?
            .get(format!("https://world.openfoodfacts.org/api/v2/product/{code}.json"))
            .query(&[("fields","code,product_name,product_name_nl,brands,countries_tags,nutriments,nutrition_data_per")]).send().await?;
        ensure!(
            body.status() != reqwest::StatusCode::NOT_FOUND,
            "Unknown barcode"
        );
        let body = body.error_for_status()?.json::<Value>().await?;
        ensure!(body["product"]["code"] == code, "Unknown barcode");
        let item = normalize(&body["product"]).context("Product has no name")?;
        self.conn()?.execute(
            "INSERT INTO products(code,data) VALUES(?,?) ON CONFLICT DO NOTHING",
            params![code, item.to_string()],
        )?;
        Ok(credit_product(item))
    }

    async fn fetch_products(query: &str, tag: &str) -> Result<Vec<(Value, bool)>> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("MacroMCP/0.1 (https://github.com/abcdan/MacroMCP)")
            .build()?;
        let language = if tag == "en:netherlands" { "nl" } else { "en" };
        let worldwide = async {
            Ok::<_, anyhow::Error>(if let Some(terms) = ah_product_terms(query) {
                let literal = format!("ah {terms}");
                let brand =
                    format!(r#"{terms} AND (brands:"albert-heijn" OR brands:"xx:albert-heijn")"#);
                let (literal, branded) = tokio::join!(
                    search_index(&client, &literal, language),
                    search_index(&client, &brand, language)
                );
                match (literal, branded) {
                    (Ok(mut hits), Ok(extra)) => {
                        hits.extend(extra);
                        hits
                    }
                    (Ok(hits), Err(_)) | (Err(_), Ok(hits)) if !hits.is_empty() => hits,
                    (Err(e), _) | (_, Err(e)) => return Err(e),
                }
            } else {
                search_index(&client, query, language).await?
            })
        };
        let regional_query = format!(r#"({query}) AND countries:"{tag}""#);
        let (world, regional) =
            tokio::join!(worldwide, search_index(&client, &regional_query, language));
        let mut items = match (world, regional) {
            (Ok(mut world), Ok(region)) => {
                world.extend(region);
                world
            }
            (Ok(world), Err(_)) => world,
            (Err(_), Ok(region)) if !region.is_empty() => region,
            (Err(e), _) => return Err(e),
        };
        let mut seen = std::collections::HashSet::new();
        items.retain(|p| seen.insert(p["barcode"].as_str().unwrap_or_default().to_owned()));
        items.sort_by_key(|i| !sold_in(i, tag));
        items.truncate(15);
        Ok(stream::iter(items)
            .map(|item| complete_label(&client, item))
            .buffered(4)
            .collect()
            .await)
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
        let country = preferred_country(&self.conn()?)?;
        let tag = country_tag(&country)?;
        let old = self
            .conn()?
            .query_row(
                "SELECT results, unixepoch()-saved < 86400 FROM regional_searches WHERE country=? AND query=?",
                [&country,&key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        let cached = |raw: &str, status: &str| -> Result<Value> {
            let c = self.conn()?;
            let mut items: Vec<Value> = serde_json::from_str(raw)?;
            items.sort_by_key(|item| !sold_in(item, tag));
            for item in &mut items {
                let preferred = sold_in(item, tag);
                if let Some(label) = c
                    .query_row(
                        "SELECT data FROM effective_products WHERE code=?",
                        [item["barcode"].as_str()],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                {
                    *item = serde_json::from_str(&label)?;
                }
                item["sold_in_preferred_country"] = json!(preferred);
            }
            Ok(
                json!({"preferred_country":country,"source":"Open Food Facts","attribution":attribution(),"cache":status,"products":items}),
            )
        };
        if let Some((raw, true)) = &old {
            return cached(raw, "fresh");
        }
        let labels = match Self::fetch_products(&key, tag).await {
            Ok(labels) => labels,
            Err(_) if old.is_some() => return cached(&old.unwrap().0, "stale"),
            Err(e) => {
                let fallback=self.conn()?.query_row("SELECT results FROM (SELECT results,saved FROM regional_searches WHERE query=?1 UNION ALL SELECT results,saved FROM searches WHERE query=?1) ORDER BY saved DESC LIMIT 1",[&key],|r|r.get::<_,String>(0)).optional()?;
                if let Some(raw) = fallback {
                    return cached(&raw, "stale");
                }
                return Err(e.context("Product search unavailable"));
            }
        };
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        let mut items = Vec::with_capacity(labels.len());
        let mut all_checked = true;
        for (mut item, checked) in labels {
            if !checked {
                all_checked = false;
                // Keep known label values when a sparse index hit or a transient lookup lacks them.
                let prior: Option<String> = tx
                    .query_row(
                        "SELECT data FROM products WHERE code=?",
                        [item["barcode"].as_str()],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(raw) = prior {
                    let previous: Value = serde_json::from_str(&raw)?;
                    let basis = if item["per_100ml"].is_object() {
                        "per_100ml"
                    } else {
                        "per_100g"
                    };
                    for (key, _) in LABEL_FIELDS {
                        if item[basis][key].is_null() && previous[basis][key].is_number() {
                            item[basis][key] = previous[basis][key].clone();
                        }
                    }
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO products(code,data) VALUES(?,?)",
                params![item["barcode"].as_str(), item.to_string()],
            )?;
            items.push(item);
        }
        let raw = serde_json::to_string(&items)?;
        tx.execute(
            "INSERT OR REPLACE INTO regional_searches(country,query,results,saved) VALUES(?,?,?,unixepoch()-?)",
            params![country,key, raw, if all_checked { 0 } else { 86400 - 120 }],
        )?;
        tx.commit()?;
        cached(&raw, "updated")
    }

    pub fn portion(&self, c: &Connection, p: Portion) -> Result<Value> {
        ensure!(
            p.grams.is_finite() && p.grams > 0.0,
            "Weight must be positive"
        );
        let raw: String = c
            .query_row(
                "SELECT data FROM effective_products WHERE code=?",
                [&p.barcode],
                |r| r.get(0),
            )
            .optional()?
            .context("Search for the product before logging it")?;
        let item: Value = serde_json::from_str(&raw)?;
        ensure!(
            !item["per_100ml"].is_object(),
            "Volume-based label: use log_drink with milliliters"
        );
        let n = |key: &str| -> Result<f64> {
            Ok(item["per_100g"][key].as_f64().with_context(|| {
                format!("Missing {key} on this label. Use log_food with confirmed totals.")
            })? * p.grams
                / 100.0)
        };
        let result = self.insert_in(
            c,
            Entry {
                request_id: None,
                date: p.date,
                meal: p.meal,
                local_time: p.local_time,
                food: format!(
                    "{} ({} g)",
                    item["name"].as_str().context("Missing name")?,
                    p.grams
                ),
                kcal: n("kcal")?,
                protein_g: n("protein_g")?,
                carbs_g: n("carbs_g")?,
                fat_g: n("fat_g")?,
            },
        )?;
        diary::remember(
            c,
            &result,
            item["name"].as_str().context("Missing name")?,
            p.grams,
            "g",
        )?;
        diary::remember_barcode(c, &result, &p.barcode)?;
        Ok(if item["label_source"] == "personal" {
            result
        } else {
            credit_product(result)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retailer_terms_preserve_the_product_and_ignore_substrings() {
        assert_eq!(
            ah_product_terms("ah volle kwark").as_deref(),
            Some("volle kwark")
        );
        assert_eq!(
            ah_product_terms("kwark albert heijn").as_deref(),
            Some("kwark")
        );
        assert_eq!(ah_product_terms("tahini"), None);
        assert_eq!(ah_product_terms("ah"), None);
    }
    #[test]
    fn barcode_lookup_fills_only_missing_per_100g_fields() {
        let mut item =
            normalize(&json!({"code":"1","product_name":"Kwark","nutriments":{"proteins_100g":9}}))
                .unwrap();
        fill_label(
            &mut item,
            &json!({"fat_100g":0,"proteins_100g":7,"energy-kcal_100g":52,"carbohydrates_serving":6}),
        );
        assert_eq!(
            item["per_100g"],
            json!({"fat_g":0.0,"kcal":52.0,"protein_g":9,"carbs_g":null})
        );
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct PersonalLabel {
    pub barcode: String,
    pub name: String,
    pub label: drinks::DrinkLabel,
}
impl MacroLog {
    pub fn save_label(&self, p: PersonalLabel) -> Result<Value> {
        ensure!(
            !p.name.trim().is_empty()
                && p.name.len() <= 200
                && !p.barcode.trim().is_empty()
                && p.barcode.len() <= 64,
            "Supply a name and barcode"
        );
        let (basis, n) = match p.label {
            drinks::DrinkLabel::Per100g(n) => ("per_100g", n),
            drinks::DrinkLabel::Per100ml(n) => ("per_100ml", n),
        };
        ensure!(n.valid(), "Invalid nutrition");
        let item =
            json!({"name":p.name.trim(),"barcode":p.barcode,"label_source":"personal",(basis):n});
        self.conn()?.execute("INSERT INTO personal_labels VALUES(?,?) ON CONFLICT(code) DO UPDATE SET data=excluded.data",params![p.barcode,item.to_string()])?;
        Ok(item)
    }
    pub fn remove_label(&self, p: Barcode) -> Result<Value> {
        Ok(
            json!({"removed":self.conn()?.execute("DELETE FROM personal_labels WHERE code=?",[p.barcode])?>0}),
        )
    }
}
