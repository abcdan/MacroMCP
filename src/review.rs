use super::*;
use chrono::{Datelike, Days};
use std::collections::BTreeMap;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Completion {
    pub date: String,
    pub complete: bool,
}

#[derive(Default, serde::Serialize)]
struct MetricReview {
    total: f64,
    completed_total: f64,
    completed_average: Option<f64>,
    days_with_goal: u32,
    below: u32,
    reached: u32,
    over: u32,
}

fn week(c: &Connection, start: NaiveDate) -> Result<Value> {
    let mut days = Vec::new();
    let mut metrics = BTreeMap::<String, MetricReview>::new();
    let mut completed = 0;
    for offset in 0..7 {
        let day = start
            .checked_add_days(Days::new(offset))
            .ok_or_else(|| anyhow::anyhow!("Date out of range"))?
            .to_string();
        let (complete,logged):(bool,bool)=c.query_row("SELECT EXISTS(SELECT 1 FROM complete_days WHERE date=?1), EXISTS(SELECT 1 FROM entries WHERE date=?1) OR EXISTS(SELECT 1 FROM drinks WHERE date=?1)",[&day],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let progress = goals::progress(c, &day)?;
        completed += u32::from(complete);
        for (key, value) in progress["consumed"].as_object().unwrap() {
            let metric = metrics.entry(key.clone()).or_default();
            let total = value.as_f64().unwrap();
            metric.total += total;
            if complete {
                metric.completed_total += total;
                if let Some(status) = progress["goals"][key]["status"].as_str() {
                    metric.days_with_goal += 1;
                    match status {
                        "below" => metric.below += 1,
                        "reached" => metric.reached += 1,
                        "over" => metric.over += 1,
                        _ => unreachable!(),
                    }
                }
            }
        }
        days.push(json!({"date":day,"status":if complete {"complete"} else if logged {"partial"} else {"empty"}}));
    }
    if completed > 0 {
        for metric in metrics.values_mut() {
            metric.completed_average = Some(metric.completed_total / f64::from(completed));
        }
    }
    Ok(
        json!({"start":start.to_string(),"end":days[6]["date"],"days":days,"completed_days":completed,"metrics":metrics}),
    )
}
impl MacroLog {
    pub fn complete(&self, p: Completion) -> Result<Value> {
        date(&p.date)?;
        let c = self.conn()?;
        if p.complete {
            c.execute("INSERT OR IGNORE INTO complete_days VALUES(?)", [&p.date])?;
        } else {
            c.execute("DELETE FROM complete_days WHERE date=?", [&p.date])?;
        }
        Ok(json!({"date":p.date,"complete":p.complete}))
    }
    pub fn review(&self, p: goals::Day) -> Result<Value> {
        let day = date(&p.date)?;
        let start = day
            .checked_sub_days(Days::new(day.weekday().num_days_from_monday().into()))
            .ok_or_else(|| anyhow::anyhow!("Date out of range"))?;
        let previous = start
            .checked_sub_days(Days::new(7))
            .ok_or_else(|| anyhow::anyhow!("Date out of range"))?;
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        Ok(json!({"current":week(&tx,start)?,"previous":week(&tx,previous)?}))
    }
}
