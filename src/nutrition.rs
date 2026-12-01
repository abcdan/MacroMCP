use super::*;
use serde::Serialize;

#[derive(Clone, Copy, Default, Deserialize, Serialize, schemars::JsonSchema)]
pub struct Nutrition {
    pub kcal: f64,
    pub protein_g: f64,
    pub carbs_g: f64,
    pub fat_g: f64,
}

impl Nutrition {
    pub fn valid(self) -> bool {
        [self.kcal, self.protein_g, self.carbs_g, self.fat_g]
            .iter()
            .all(|n| n.is_finite() && *n >= 0.0)
    }
    pub fn scaled(self, factor: f64) -> Result<Self> {
        let n = Self {
            kcal: self.kcal * factor,
            protein_g: self.protein_g * factor,
            carbs_g: self.carbs_g * factor,
            fat_g: self.fat_g * factor,
        };
        ensure!(n.valid(), "Invalid nutrition or portion");
        Ok(n)
    }
    fn add(&mut self, n: Self) {
        self.kcal += n.kcal;
        self.protein_g += n.protein_g;
        self.carbs_g += n.carbs_g;
        self.fat_g += n.fat_g;
    }
}
#[derive(Serialize, Deserialize)]
pub struct Preview {
    pub title: String,
    pub revision: i64,
    pub per_serving: Option<Nutrition>,
    pub missing: Vec<Value>,
}

pub fn preview(c: &Connection, id: i64) -> Result<Preview> {
    let (body, revision): (String, i64) =
        c.query_row("SELECT body,revision FROM recipes WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let recipe: recipes::Recipe = serde_json::from_str(&body)?;
    let mut total = Nutrition::default();
    let mut missing = Vec::new();
    for i in recipe.ingredients {
        let mut needs = Vec::new();
        if i.grams.is_none() {
            needs.push("grams")
        }
        let label = match (i.per_100g, i.barcode.as_ref()) {
            (Some(n), _) => Some(n),
            (None, Some(code)) => {
                use rusqlite::OptionalExtension;
                let raw: Option<String> = c
                    .query_row(
                        "SELECT json_extract(data,'$.per_100g') FROM effective_products WHERE code=?",
                        [code],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                raw.and_then(|s| serde_json::from_str::<Nutrition>(&s).ok())
                    .filter(|n| n.valid())
            }
            _ => None,
        };
        if label.is_none() {
            needs.push("per_100g")
        }
        if let (Some(g), Some(n)) = (i.grams, label) {
            total.add(n.scaled(g / 100.0)?)
        } else {
            missing.push(json!({"ingredient":i.key,"name":i.name,"needs":needs}));
        }
    }
    let per_serving = if missing.is_empty() {
        Some(total.scaled(1.0 / recipe.servings as f64)?)
    } else {
        None
    };
    Ok(Preview {
        title: recipe.title,
        revision,
        per_serving,
        missing,
    })
}
