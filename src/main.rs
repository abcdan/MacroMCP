mod diary;
mod drinks;
mod goals;
mod host;
mod meals;
mod nutrition;
mod plans;
mod products;
mod recipe_fit;
mod recipes;
mod review;
mod shopping;
mod suggestions;
mod usual;
use anyhow::{Result, ensure};
use chrono::NaiveDate;
use products::{Portion, Search};
use rmcp::{
    ServerHandler, ServiceExt, handler::server::wrapper::Parameters, model::*, tool, tool_handler,
    tool_router,
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

#[derive(Clone)]
struct MacroLog {
    db: PathBuf,
    timezone: chrono_tz::Tz,
}

#[derive(serde::Serialize, Deserialize, schemars::JsonSchema)]
struct Entry {
    /// Reuse this key when retrying the same log operation.
    pub request_id: Option<String>,
    /// Local calendar date, YYYY-MM-DD.
    date: String,
    food: String,
    /// Optional meal label for this portion.
    meal: Option<meals::Meal>,
    /// Local time eaten, HH:MM, when known. For delayed logging supply the actual meal time.
    local_time: Option<String>,
    /// Calories and grams are totals for the portion eaten.
    kcal: f64,
    protein_g: f64,
    carbs_g: f64,
    fat_g: f64,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Period {
    /// Inclusive start date, YYYY-MM-DD.
    start: String,
    /// Inclusive end date, YYYY-MM-DD.
    end: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct EntryId {
    id: i64,
}

fn date(s: &str) -> Result<NaiveDate> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")?;
    ensure!(s == d.to_string(), "Use YYYY-MM-DD");
    Ok(d)
}

fn reply(r: Result<Value>) -> Result<String, String> {
    r.map(|v| v.to_string()).map_err(|e| e.to_string())
}

impl MacroLog {
    fn open(db: PathBuf) -> Result<Self> {
        let timezone = std::env::var("MACROMCP_TIMEZONE")
            .unwrap_or_else(|_| "Europe/Amsterdam".into())
            .parse()
            .map_err(|_| {
                anyhow::anyhow!("Invalid MACROMCP_TIMEZONE. Use an IANA timezone name.")
            })?;
        let app = Self { db, timezone };
        app.conn()?.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS entries(id INTEGER PRIMARY KEY AUTOINCREMENT, date TEXT NOT NULL, food TEXT NOT NULL, kcal REAL NOT NULL, protein REAL NOT NULL, carbs REAL NOT NULL, fat REAL NOT NULL);
            CREATE INDEX IF NOT EXISTS entries_date ON entries(date);")?;
        usual::init(&app.conn()?)?;
        diary::init(&app.conn()?)?;
        drinks::init(&app.conn()?)?;
        meals::init(app.conn()?)?;
        goals::init(
            &app.conn()?,
            &chrono::Utc::now()
                .with_timezone(&timezone)
                .date_naive()
                .to_string(),
        )?;
        products::init(&app.conn()?)?;
        plans::init(&app.conn()?)?;
        recipes::init(&app.conn()?)?;
        suggestions::init(&app.conn()?)?;
        Ok(app)
    }
    fn conn(&self) -> Result<Connection> {
        let c = Connection::open(&self.db)?;
        c.pragma_update(None, "foreign_keys", true)?;
        c.busy_timeout(Duration::from_secs(5))?;
        Ok(c)
    }
    fn insert_in(&self, tx: &Connection, e: Entry) -> Result<Value> {
        let day = date(&e.date)?;
        let time = e.local_time.as_deref().map(meals::local_time).transpose()?;
        ensure!(
            !e.food.trim().is_empty() && e.food.len() <= 300,
            "Supply a food name of up to 300 bytes"
        );
        ensure!(
            [e.kcal, e.protein_g, e.carbs_g, e.fat_g]
                .iter()
                .all(|n| n.is_finite() && *n >= 0.0),
            "Nutrition must be finite and nonnegative"
        );
        tx.execute(
            "INSERT INTO entries(date,food,kcal,protein,carbs,fat,meal) VALUES(?,?,?,?,?,?,?)",
            params![
                e.date,
                e.food.trim(),
                e.kcal,
                e.protein_g,
                e.carbs_g,
                e.fat_g,
                e.meal.as_ref().and_then(meals::Meal::label)
            ],
        )?;
        let mut response = json!({"id":tx.last_insert_rowid()});
        if e.meal.is_none() {
            let now = chrono::Utc::now().with_timezone(&self.timezone);
            let time = time.or_else(|| (day == now.date_naive()).then_some(now.time()));
            response["meal_follow_up"] = meals::suggestion(time);
        }
        let progress = goals::progress(tx, &e.date)?;
        if progress["goals"].as_object().is_some_and(|g| !g.is_empty()) {
            response["daily_progress"] = progress;
        }
        Ok(response)
    }
    fn list(&self, p: Period) -> Result<Value> {
        ensure!(date(&p.start)? <= date(&p.end)?, "End must follow start");
        let c = self.conn()?;
        let mut stmt=c.prepare("SELECT id,date,food,kcal,protein,carbs,fat,meal FROM entries WHERE date BETWEEN ? AND ? ORDER BY date,id")?;
        let rows=stmt.query_map([p.start,p.end],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"date":r.get::<_,String>(1)?,"food":r.get::<_,String>(2)?,"kcal":r.get::<_,f64>(3)?,"protein_g":r.get::<_,f64>(4)?,"carbs_g":r.get::<_,f64>(5)?,"fat_g":r.get::<_,f64>(6)?,"meal":r.get::<_,Option<String>>(7)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!(rows))
    }
}
#[tool_router]
impl MacroLog {
    #[tool(
        description = "Log a scheduled snapshot once, optionally overriding the number of servings eaten."
    )]
    fn log_planned_meal(
        &self,
        Parameters(input): Parameters<plans::LogPlan>,
    ) -> Result<String, String> {
        reply(self.write("planned_meal", input, Self::record_plan))
    }

    #[tool(
        description = "Build a shopping list for pending plans. Weighed ingredients scale with servings. Free-text quantities include their recipe multiplier."
    )]
    fn get_shopping_list(&self, Parameters(input): Parameters<Period>) -> Result<String, String> {
        reply(self.shopping(input))
    }

    #[tool(
        description = "Schedule servings of the current recipe revision and save its ingredients and nutrition."
    )]
    fn schedule_recipe(
        &self,
        Parameters(input): Parameters<plans::Schedule>,
    ) -> Result<String, String> {
        reply(self.write("schedule", input, Self::schedule))
    }
    #[tool(description = "List scheduled meals and their status over an inclusive date range.")]
    fn list_planned_meals(&self, Parameters(input): Parameters<Period>) -> Result<String, String> {
        reply(self.plans(input))
    }
    #[tool(description = "Update the date, meal and servings of a pending plan.")]
    fn reschedule_planned_meal(
        &self,
        Parameters(input): Parameters<plans::Move>,
    ) -> Result<String, String> {
        reply(self.move_plan(input))
    }
    #[tool(description = "Cancel an unlogged planned meal.")]
    fn cancel_planned_meal(
        &self,
        Parameters(input): Parameters<plans::PlanId>,
    ) -> Result<String, String> {
        reply(self.cancel_plan(input))
    }

    #[tool(description = "Mark a diary day complete or reopen it.")]
    fn set_day_complete(
        &self,
        Parameters(input): Parameters<review::Completion>,
    ) -> Result<String, String> {
        reply(self.complete(input))
    }
    #[tool(
        description = "Compare a calendar week and the previous week, with averages for completed days."
    )]
    fn get_weekly_review(
        &self,
        Parameters(input): Parameters<goals::Day>,
    ) -> Result<String, String> {
        reply(self.review(input))
    }

    #[tool(
        description = "Return recently logged products with their latest quantity and use count."
    )]
    fn recent_products(
        &self,
        Parameters(input): Parameters<diary::Recent>,
    ) -> Result<String, String> {
        reply(self.recent(input))
    }

    #[tool(description = "Save a personal nutrition label using its measured basis.")]
    fn save_product_label(
        &self,
        Parameters(input): Parameters<products::PersonalLabel>,
    ) -> Result<String, String> {
        reply(self.save_label(input))
    }
    #[tool(description = "Remove a personal label to restore the upstream product.")]
    fn remove_product_label(
        &self,
        Parameters(input): Parameters<products::Barcode>,
    ) -> Result<String, String> {
        reply(self.remove_label(input))
    }

    #[tool(
        description = "Look up a barcode using the local cache or Open Food Facts. Carry the returned attribution into public displays."
    )]
    async fn lookup_product(
        &self,
        Parameters(input): Parameters<products::Barcode>,
    ) -> Result<String, String> {
        reply(self.lookup(&input.barcode).await)
    }

    #[tool(
        description = "On request, rank saved recipes for a diary date against remaining calories and protein. Show portion, nutrition and signed remaining amounts. A negative kcal balance exceeds the target. Unclassified recipes remain eligible."
    )]
    fn suggest_recipe_portions(
        &self,
        Parameters(input): Parameters<recipe_fit::Query>,
    ) -> Result<String, String> {
        reply(self.recipe_fit(input))
    }

    #[tool(
        description = "List saved usual meals and their item keys, default portions and drinks."
    )]
    fn list_usual_meals(&self) -> Result<String, String> {
        reply(self.usuals())
    }

    #[tool(
        description = "Log all saved items atomically, optionally scaling or skipping individual items just for this meal."
    )]
    fn log_usual_meal(&self, Parameters(input): Parameters<usual::Log>) -> Result<String, String> {
        reply(self.write("usual", input, Self::log_usual))
    }

    #[tool(
        description = "Create or replace a named usual meal with its default meal label and named products, foods or drinks."
    )]
    fn save_usual_meal(
        &self,
        Parameters(input): Parameters<usual::Template>,
    ) -> Result<String, String> {
        reply(self.save_usual(input))
    }

    #[tool(
        description = "Correct an entry in place by quantity or replacement nutrition totals. Returns recalculated progress."
    )]
    fn correct_entry(
        &self,
        Parameters(input): Parameters<diary::Correction>,
    ) -> Result<String, String> {
        reply(self.write("correct", input, Self::correct))
    }

    #[tool(
        description = "Log a positive number of recipe servings. Incomplete recipes return missing ingredients before any entry is written."
    )]
    fn log_recipe(
        &self,
        Parameters(input): Parameters<recipes::Serving>,
    ) -> Result<String, String> {
        reply(self.write("recipe", input, Self::record_recipe))
    }

    #[tool(
        description = "Preview nutrition per serving. Reports missing weights or labels by ingredient."
    )]
    fn preview_recipe(&self, Parameters(input): Parameters<recipes::Id>) -> Result<String, String> {
        reply(
            self.conn()
                .and_then(|c| Ok(json!(nutrition::preview(&c, input.id)?))),
        )
    }

    #[tool(
        description = "Log a beverage and its consumed volume in milliliters. Returns the updated fluid total for that diary date. Include a nutrition label or cached barcode to count calories and macros in the same write."
    )]
    fn log_drink(&self, Parameters(input): Parameters<drinks::Drink>) -> Result<String, String> {
        reply(self.write("drink", input, Self::record_drink))
    }
    #[tool(
        description = "Read drink entries, daily fluid totals and the period total in milliliters. Start and end are inclusive."
    )]
    fn list_drinks(&self, Parameters(period): Parameters<Period>) -> Result<String, String> {
        reply(self.drinks_in_period(period))
    }
    #[tool(description = "Delete a drink using the ID from log_drink or list_drinks.")]
    fn delete_drink(&self, Parameters(input): Parameters<EntryId>) -> Result<String, String> {
        reply(self.conn().and_then(|c| {
            Ok(json!({"deleted":c.execute("DELETE FROM drinks WHERE id=?",[input.id])?}))
        }))
    }

    #[tool(
        description = "Assign or correct the meal for an existing food entry by ID. Use unlabeled to clear the label."
    )]
    fn set_entry_meal(
        &self,
        Parameters(input): Parameters<meals::LabelEntry>,
    ) -> Result<String, String> {
        reply(self.label_entry(input))
    }
    #[tool(
        description = "Compare logged calories, grams of each macro and entry counts by meal over an inclusive date range. Unlabeled entries are counted separately."
    )]
    fn get_meal_summary(&self, Parameters(p): Parameters<Period>) -> Result<String, String> {
        reply(self.meal_summary(p))
    }

    #[tool(
        description = "Set daily kcal, protein_g, carbs_g, fat_g or fluid_ml targets for this diary. Supply a goals object with just the metrics to change. A null value removes that target."
    )]
    fn set_daily_goals(
        &self,
        Parameters(update): Parameters<goals::Update>,
    ) -> Result<String, String> {
        reply(self.update_goals(update))
    }
    #[tool(
        description = "Read totals for a diary date and compare them with the currently configured daily targets. Reports below, reached or over and the amount remaining or over."
    )]
    fn get_daily_progress(
        &self,
        Parameters(day): Parameters<goals::Day>,
    ) -> Result<String, String> {
        reply(self.read_progress(day))
    }

    #[tool(description = "Save or edit a suggestion linked to a recipe or ingredient.")]
    fn save_suggestion(
        &self,
        Parameters(input): Parameters<suggestions::Save>,
    ) -> Result<String, String> {
        reply(self.save_idea(input))
    }
    #[tool(description = "Read saved suggestions for a recipe ID.")]
    fn list_suggestions(
        &self,
        Parameters(input): Parameters<recipes::Id>,
    ) -> Result<String, String> {
        reply(self.ideas(input.id))
    }
    #[tool(description = "Remove a suggestion by its suggestion ID.")]
    fn delete_suggestion(
        &self,
        Parameters(input): Parameters<recipes::Id>,
    ) -> Result<String, String> {
        reply(self.conn().and_then(|c| {
            Ok(json!({"deleted":c.execute("DELETE FROM suggestions WHERE id=?",[input.id])?}))
        }))
    }
    #[tool(
        description = "Create or import a recipe. Edit by sending its ID, latest revision and revised recipe."
    )]
    fn save_recipe(&self, Parameters(input): Parameters<recipes::Save>) -> Result<String, String> {
        reply(self.save_recipe_data(input))
    }
    #[tool(description = "Read a recipe for editing.")]
    fn get_recipe(&self, Parameters(input): Parameters<recipes::Id>) -> Result<String, String> {
        reply(self.recipe_data(input.id))
    }
    #[tool(description = "List saved recipe titles and IDs.")]
    fn list_recipes(&self) -> Result<String, String> {
        reply(self.recipe_list())
    }
    #[tool(
        description = "Export just this recipe as portable JSON. Send the returned recipe to someone who can import it using save_recipe."
    )]
    fn share_recipe(&self, Parameters(input): Parameters<recipes::Id>) -> Result<String, String> {
        reply(
            self.recipe_data(input.id)
                .map(|r| json!({"recipe":r["recipe"]})),
        )
    }
    #[tool(
        description = "Set the diary's preferred country for worldwide product search using a two-letter country code."
    )]
    fn set_product_country(
        &self,
        Parameters(input): Parameters<products::CountrySetting>,
    ) -> Result<String, String> {
        reply(self.change_product_country(input))
    }
    #[tool(description = "Read the diary's preferred country for product search.")]
    fn get_product_country(&self) -> Result<String, String> {
        reply(self.product_country())
    }
    #[tool(
        description = "Search Open Food Facts worldwide, with products from the preferred country ranked first. Include the returned source and license credit when publishing results."
    )]
    async fn search_products(&self, Parameters(s): Parameters<Search>) -> Result<String, String> {
        reply(self.search(s).await)
    }
    #[tool(
        description = "Log a weighed portion by barcode, including products not previously searched. Use a known meal label directly. If meal_follow_up is returned, ask its question and apply the answer with set_entry_meal to this entry. Returns daily progress when goals are set."
    )]
    async fn log_product(&self, Parameters(p): Parameters<Portion>) -> Result<String, String> {
        self.lookup(&p.barcode).await.map_err(|e| e.to_string())?;
        reply(self.write("product", p, Self::portion))
    }
    #[tool(
        description = "Record one portion with its total calories and macronutrients. Use a known meal label directly. If meal_follow_up is returned, ask its question and apply the answer with set_entry_meal to this entry. Returns daily progress when goals are set."
    )]
    fn log_food(&self, Parameters(e): Parameters<Entry>) -> Result<String, String> {
        reply(self.write("food", e, Self::insert_in))
    }
    #[tool(description = "Read food entries over an inclusive calendar date range.")]
    fn list_entries(&self, Parameters(p): Parameters<Period>) -> Result<String, String> {
        reply(self.list(p))
    }
    #[tool(description = "Delete a food log entry by its id.")]
    fn delete_entry(&self, Parameters(e): Parameters<EntryId>) -> Result<String, String> {
        reply((|| {
            let n = self
                .conn()?
                .execute("DELETE FROM entries WHERE id=?", [e.id])?;
            Ok(json!({"deleted":n}))
        })())
    }
}

#[rmcp::prompt_handler]
#[tool_handler]
impl ServerHandler for MacroLog {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_prompts()
                .enable_tools()
                .build(),
        )
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    let app = MacroLog::open(
        std::env::var_os("MACROMCP_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|| "macromcp.sqlite".into()),
    )?;
    let diary = app.clone();
    let builder = laravel::Application::configure().with_services(move |services| {
        services.instance(diary);
    });
    if std::env::args().nth(1).as_deref() == Some("serve") {
        return host::serve(builder, app).await;
    }
    let application = builder.try_create()?;
    application
        .boot()
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let diary = application.resolve::<MacroLog>().await;
    application
        .scope(async || {
            (*diary)
                .clone()
                .serve(rmcp::transport::stdio())
                .await?
                .waiting()
                .await?;
            Ok::<(), anyhow::Error>(())
        })
        .await?;
    Ok(())
}

use rmcp::{prompt, prompt_router};

const GUIDANCE: &str = "Ask whether the user would like healthy meal or ingredient suggestions. If they agree, ask about their preferences, allergies and available ingredients. If they want a meal that fits their remaining daily goals, use suggest_recipe_portions to compare saved portions and show the numbers. Search for suitable options yourself using search_products and available recipe or web search tools. Check product labels and explain how the options fit what the user asked for. Offer to save a suggestion alongside its recipe or ingredient. Keep the original recipe until the user asks to edit it.";
#[prompt_router]
impl MacroLog {
    #[prompt(
        description = "Ask about preferences and search for healthy recipe or ingredient ideas."
    )]
    async fn healthy_suggestions(&self) -> Vec<PromptMessage> {
        vec![PromptMessage::new_text(Role::User, GUIDANCE)]
    }
}
