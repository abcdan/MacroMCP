use super::*;
use nutrition::Nutrition;
use serde::Serialize;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Query {
    pub date: String,
    /// Optional meal filter. Unclassified recipes are included and identified.
    pub meal: Option<meals::Meal>,
}
#[derive(Serialize)]
struct Candidate {
    recipe_id: i64,
    title: String,
    meal: Option<String>,
    servings: f64,
    nutrition: Nutrition,
    kcal_left_after: Option<f64>,
    protein_g_left_after: Option<f64>,
    #[serde(skip)]
    score: f64,
}
impl Candidate {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        let exceeds = |c: &Self| c.kcal_left_after.is_some_and(|n| n < -1e-8);
        exceeds(self)
            .cmp(&exceeds(other))
            .then(self.score.total_cmp(&other.score))
            .then(
                (self.servings - 1.0)
                    .abs()
                    .total_cmp(&(other.servings - 1.0).abs()),
            )
            .then(self.recipe_id.cmp(&other.recipe_id))
    }
}
impl MacroLog {
    pub fn recipe_fit(&self, input: Query) -> Result<Value> {
        date(&input.date)?;
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        let progress = goals::progress(&tx, &input.date)?;
        let remaining = |key: &str| {
            progress["goals"][key]["target"]
                .as_f64()
                .map(|t| t - progress["consumed"][key].as_f64().unwrap_or_default())
        };
        let kcal = remaining("kcal");
        let protein = remaining("protein_g");
        ensure!(
            kcal.is_some() || protein.is_some(),
            "Set a daily kcal or protein_g goal to rank recipes"
        );
        let mut stmt =
            tx.prepare("SELECT id,json_extract(body,'$.meal') FROM recipes ORDER BY id")?;
        let requested = input.meal.as_ref().and_then(meals::Meal::label);
        let mut ranked = Vec::new();
        let mut incomplete = Vec::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            let meal: Option<String> = row.get(1)?;
            if let (Some(wanted), Some(actual)) = (requested, meal.as_deref())
                && wanted != actual
            {
                continue;
            }
            let preview = nutrition::preview(&tx, id)?;
            let Some(label) = preview.per_serving else {
                incomplete
                    .push(json!({"recipe_id":id,"title":preview.title,"missing":preview.missing}));
                continue;
            };
            let mut best: Option<Candidate> = None;
            for servings in [0.5, 1.0, 1.5, 2.0] {
                let n = label.scaled(servings)?;
                let kcal_left = kcal.map(|v| v - n.kcal);
                let protein_left = protein.map(|v| v - n.protein_g);
                // Compare energy distance and protein shortfall as fractions of their daily goals.
                let distance = |delta: f64, key: &str| {
                    delta
                        / progress["goals"][key]["target"]
                            .as_f64()
                            .unwrap_or(1.0)
                            .max(1.0)
                };
                let score = kcal_left.map_or(0.0, |v| distance(v.abs(), "kcal"))
                    + protein_left.map_or(0.0, |v| distance(v.max(0.0), "protein_g"));
                let candidate = Candidate {
                    recipe_id: id,
                    title: preview.title.clone(),
                    meal: meal.clone(),
                    servings,
                    nutrition: n,
                    kcal_left_after: kcal_left,
                    protein_g_left_after: protein_left,
                    score,
                };
                if best
                    .as_ref()
                    .is_none_or(|old| candidate.compare(old).is_lt())
                {
                    best = Some(candidate)
                }
            }
            if let Some(best) = best {
                ranked.push(best)
            }
        }
        ranked.sort_by(Candidate::compare);
        ranked.truncate(5);
        Ok(
            json!({"date":input.date,"kcal_left_before":kcal,"protein_g_left_before":protein,"suggestions":ranked,"incomplete_recipes":incomplete}),
        )
    }
}
