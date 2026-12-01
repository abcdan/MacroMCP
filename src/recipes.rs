use super::*;
use rusqlite::OptionalExtension;
use serde::Serialize;

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct Ingredient {
    /// Unique, stable label within this recipe, such as oats.
    pub key: String,
    pub name: String,
    pub amount: String,
    pub grams: Option<f64>,
    pub per_100g: Option<nutrition::Nutrition>,
    pub barcode: Option<String>,
}
#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct Recipe {
    /// Optional meal category for recipe suggestions.
    pub meal: Option<meals::Meal>,
    pub title: String,
    pub servings: u32,
    pub ingredients: Vec<Ingredient>,
    pub instructions: String,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct Save {
    pub recipe: Recipe,
    /// Omit both id and revision for a new recipe or imported copy.
    pub id: Option<i64>,
    pub revision: Option<i64>,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct Id {
    pub id: i64,
}

pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS recipes(id INTEGER PRIMARY KEY AUTOINCREMENT,revision INTEGER NOT NULL DEFAULT 1,body TEXT NOT NULL);")?;
    Ok(())
}
impl MacroLog {
    pub fn save_recipe_data(&self, s: Save) -> Result<Value> {
        let r = &s.recipe;
        ensure!(
            !r.title.trim().is_empty() && r.servings > 0 && !r.ingredients.is_empty(),
            "Supply a title, positive servings and ingredients"
        );
        let mut keys = std::collections::HashSet::new();
        for i in &r.ingredients {
            ensure!(
                i.grams.is_none_or(|g| g.is_finite() && g > 0.0)
                    && i.per_100g.is_none_or(|n| n.valid()),
                "Invalid ingredient weight or label"
            );
            ensure!(
                !i.key.trim().is_empty()
                    && keys.insert(&i.key)
                    && !i.name.trim().is_empty()
                    && !i.amount.trim().is_empty(),
                "Ingredients need unique keys, names and amounts"
            );
        }
        let body = serde_json::to_string(r)?;
        let c = self.conn()?;
        let (id, revision) = match (s.id, s.revision) {
            (None, None) => {
                c.execute("INSERT INTO recipes(body) VALUES(?)", [body])?;
                (c.last_insert_rowid(), 1)
            }
            (Some(id), Some(rev)) => {
                ensure!(
                    c.execute(
                        "UPDATE recipes SET body=?,revision=revision+1 WHERE id=? AND revision=?",
                        params![body, id, rev]
                    )? == 1,
                    "Recipe missing or changed. Read it before editing."
                );
                (id, rev + 1)
            }
            _ => anyhow::bail!("Supply both id and revision to edit"),
        };
        Ok(json!({"id":id,"revision":revision}))
    }
    pub fn recipe_data(&self, id: i64) -> Result<Value> {
        let (revision, body): (i64, String) = self
            .conn()?
            .query_row("SELECT revision,body FROM recipes WHERE id=?", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("Recipe not found"))?;
        Ok(json!({"id":id,"revision":revision,"recipe":serde_json::from_str::<Value>(&body)?}))
    }
    pub fn recipe_list(&self) -> Result<Value> {
        let c = self.conn()?;
        let mut q=c.prepare("SELECT id,revision,json_extract(body,'$.title') FROM recipes ORDER BY json_extract(body,'$.title') COLLATE NOCASE,id")?;
        Ok(json!(q.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"revision":r.get::<_,i64>(1)?,"title":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?))
    }
}

#[derive(serde::Serialize, Deserialize, schemars::JsonSchema)]
pub struct Serving {
    /// Reuse this key when retrying the same log operation.
    pub request_id: Option<String>,
    pub id: i64,
    pub servings: f64,
    pub date: String,
    pub meal: Option<meals::Meal>,
    pub local_time: Option<String>,
}
impl MacroLog {
    pub fn record_recipe(&self, tx: &Connection, s: Serving) -> Result<Value> {
        ensure!(
            s.servings.is_finite() && s.servings > 0.0,
            "Supply a positive serving count"
        );
        let preview = nutrition::preview(tx, s.id)?;
        self.insert_servings(tx, preview, s.servings, s.date, s.meal, s.local_time)
    }
    pub fn insert_servings(
        &self,
        tx: &Connection,
        preview: nutrition::Preview,
        servings: f64,
        date: String,
        meal: Option<meals::Meal>,
        local_time: Option<String>,
    ) -> Result<Value> {
        let Some(label) = preview.per_serving else {
            return Ok(json!({"logged":false,"missing":preview.missing}));
        };
        let n = label.scaled(servings)?;
        let entry = Entry {
            request_id: None,
            date,
            meal,
            local_time,
            food: format!("{} ({} servings)", preview.title, servings),
            kcal: n.kcal,
            protein_g: n.protein_g,
            carbs_g: n.carbs_g,
            fat_g: n.fat_g,
        };
        let mut out = self.insert_in(tx, entry)?;
        out["logged"] = json!(true);
        diary::remember(tx, &out, &preview.title, servings, "servings")?;
        Ok(out)
    }
}
