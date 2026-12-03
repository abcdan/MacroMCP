use super::*;
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(super) struct Selection {
    view: Option<String>,
    date: Option<String>,
}

pub(super) async fn show(app: Inject<MacroLog>, Query(query): Query<Selection>) -> Response {
    let today = chrono::Utc::now()
        .with_timezone(&app.timezone)
        .date_naive()
        .to_string();
    let week = query.view.as_deref() == Some("week");
    let selected = if week {
        query.date.unwrap_or(today)
    } else {
        today
    };
    if date(&selected).is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match data(&app, week, selected) {
        Ok(data) => page("macro::dashboard", data),
        Err(error) => {
            eprintln!("Dashboard read failed: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn data(app: &MacroLog, week: bool, selected: String) -> Result<Value> {
    let day = || goals::Day {
        date: selected.clone(),
    };
    let progress = app.read_progress(day())?;
    let review = if week {
        app.review(day())?
    } else {
        Value::Null
    };
    let current = &review["current"];
    let period = || Period {
        start: current["start"].as_str().unwrap_or(&selected).into(),
        end: current["end"].as_str().unwrap_or(&selected).into(),
    };
    let entries = app.list(period())?;
    let drinks = app.drinks_in_period(period())?;
    let meals = app.meal_summary(period())?;
    let plans = app.plans(period())?;
    let mut metrics = Vec::new();
    for (key, label, unit) in [
        ("kcal", "Energy", "kcal"),
        ("protein_g", "Protein", "g"),
        ("carbs_g", "Carbs", "g"),
        ("fat_g", "Fat", "g"),
        ("fluid_ml", "Fluids", "mL"),
    ] {
        let metric = &current["metrics"][key];
        metrics.push(json!({"label":label,"unit":unit,"total":if week{&metric["total"]}else{&progress["consumed"][key]},"goal":progress["goals"][key],"average":metric["completed_average"],"previous":review["previous"]["metrics"][key]["completed_average"]}));
    }
    let mut energy = BTreeMap::new();
    for entry in entries.as_array().into_iter().flatten() {
        *energy
            .entry(entry["date"].as_str().unwrap_or_default())
            .or_insert(0.0) += entry["kcal"].as_f64().unwrap_or_default();
    }
    let mut graphs = Vec::new();
    if let Some(days) = current["days"].as_array() {
        for (title, unit) in [("Daily energy", "kcal"), ("Daily fluids", "mL")] {
            let mut bars = Vec::new();
            for day in days {
                let key = day["date"].as_str().unwrap_or_default();
                let amount = if unit == "kcal" {
                    energy.get(key).copied()
                } else {
                    drinks["daily_totals_ml"][key].as_f64()
                }
                .unwrap_or_default();
                bars.push((date(key)?.format("%a").to_string(), amount));
            }
            let peak = bars.iter().map(|(_, n)| *n).fold(1.0, f64::max);
            let bars=bars.into_iter().map(|(weekday,amount)|json!({"weekday":weekday,"amount":amount,"width":amount/peak*100.0})).collect::<Vec<_>>();
            graphs.push(json!({"title":title,"unit":unit,"bars":bars}));
        }
    }
    Ok(
        json!({"date":selected,"week":week,"metrics":metrics,"graphs":graphs,"days":current["days"],"fluid_total":drinks["total_ml"],"meals":meals["meals"],"entries":entries,"plans":plans,"nutrients":["kcal","protein_g","carbs_g","fat_g"]}),
    )
}
