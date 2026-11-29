use super::*;
#[derive(Deserialize, schemars::JsonSchema)]
pub struct Save {
    pub recipe_id: i64,
    /// Omit to attach to the whole recipe.
    pub ingredient_key: Option<String>,
    pub text: String,
    /// Optional source URL or product barcode.
    pub source: Option<String>,
    /// Existing suggestion ID to update.
    pub id: Option<i64>,
}
pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS suggestions(id INTEGER PRIMARY KEY AUTOINCREMENT,recipe_id INTEGER NOT NULL REFERENCES recipes(id),ingredient_key TEXT,body TEXT NOT NULL,source TEXT);
        CREATE INDEX IF NOT EXISTS suggestions_recipe ON suggestions(recipe_id);
        CREATE TRIGGER IF NOT EXISTS protect_suggested_ingredients BEFORE UPDATE OF body ON recipes
        WHEN EXISTS(SELECT 1 FROM suggestions WHERE recipe_id=NEW.id AND ingredient_key IS NOT NULL AND NOT EXISTS(SELECT 1 FROM json_each(NEW.body,'$.ingredients') WHERE json_extract(value,'$.key')=ingredient_key))
        BEGIN SELECT RAISE(ABORT,'Move or delete the ingredient suggestion before removing its key'); END;")?;
    Ok(())
}
impl MacroLog {
    pub fn save_idea(&self, s: Save) -> Result<Value> {
        ensure!(!s.text.trim().is_empty(), "Suggestion text is required");
        let mut c = self.conn()?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let body: String =
            tx.query_row("SELECT body FROM recipes WHERE id=?", [s.recipe_id], |r| {
                r.get(0)
            })?;
        if let Some(key) = &s.ingredient_key {
            let r: recipes::Recipe = serde_json::from_str(&body)?;
            ensure!(
                r.ingredients.iter().any(|i| &i.key == key),
                "Ingredient key missing from recipe"
            );
        }
        let id = if let Some(id) = s.id {
            ensure!(tx.execute("UPDATE suggestions SET ingredient_key=?,body=?,source=? WHERE id=? AND recipe_id=?",params![s.ingredient_key,s.text,s.source,id,s.recipe_id])?==1,"Suggestion not found on recipe");
            id
        } else {
            tx.execute(
                "INSERT INTO suggestions(recipe_id,ingredient_key,body,source) VALUES(?,?,?,?)",
                params![s.recipe_id, s.ingredient_key, s.text, s.source],
            )?;
            tx.last_insert_rowid()
        };
        tx.commit()?;
        Ok(json!({"id":id}))
    }
    pub fn ideas(&self, id: i64) -> Result<Value> {
        let c = self.conn()?;
        let mut q = c.prepare(
            "SELECT id,ingredient_key,body,source FROM suggestions WHERE recipe_id=? ORDER BY id",
        )?;
        Ok(json!(q.query_map([id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"ingredient_key":r.get::<_,Option<String>>(1)?,"text":r.get::<_,String>(2)?,"source":r.get::<_,Option<String>>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?))
    }
}
