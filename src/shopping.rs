use super::*;
use std::collections::BTreeMap;

#[derive(serde::Serialize)]
struct Item {
    name: String,
    barcode: Option<String>,
    grams: f64,
    sources: Vec<Value>,
}
impl MacroLog {
    pub fn shopping(&self, p: Period) -> Result<Value> {
        ensure!(date(&p.start)? <= date(&p.end)?, "End must follow start");
        let c = self.conn()?;
        let mut q=c.prepare("SELECT id,body,servings,date FROM planned_meals WHERE date BETWEEN ? AND ? AND cancelled=0 AND entry_id IS NULL ORDER BY date,id")?;
        let mut rows = q.query([p.start, p.end])?;
        let mut weighed = BTreeMap::new();
        let mut unmeasured = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let recipe: recipes::Recipe = serde_json::from_str(&row.get::<_, String>(1)?)?;
            let factor = row.get::<_, f64>(2)? / f64::from(recipe.servings);
            let date: String = row.get(3)?;
            for i in recipe.ingredients {
                let source = json!({"plan_id":id,"recipe":recipe.title,"ingredient_key":i.key,"date":date,"multiplier":factor});
                if let Some(grams) = i.grams {
                    let normalized = i
                        .name
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase();
                    let key = match &i.barcode {
                        Some(code) => (true, code.clone()),
                        None => (false, normalized),
                    };
                    let item = weighed.entry(key).or_insert_with(|| Item {
                        name: i.name,
                        barcode: i.barcode,
                        grams: 0.0,
                        sources: Vec::new(),
                    });
                    item.grams += grams * factor;
                    ensure!(item.grams.is_finite(), "Ingredient amount out of range");
                    item.sources.push(source);
                } else {
                    unmeasured.push(json!({"name":i.name,"barcode":i.barcode,"original_amount":i.amount,"source":source}));
                }
            }
        }
        Ok(json!({"weighed":weighed.into_values().collect::<Vec<_>>(),"unmeasured":unmeasured}))
    }
}
