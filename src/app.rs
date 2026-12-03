use super::*;
use laravel::{
    container::{Container, Registrar},
    foundation::{ApplicationBuilder, ServiceProvider},
};

pub fn configure(diary: MacroLog) -> ApplicationBuilder {
    laravel::Application::configure().with_providers(move |providers| {
        providers.add(DiaryProvider(diary));
    })
}

struct DiaryProvider(MacroLog);
impl ServiceProvider for DiaryProvider {
    fn register(&self, app: &mut Registrar) {
        app.instance(self.0.clone());
    }
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<MacroLog>()
            .await?
            .initialize_schema()
            .map_err(|e| laravel::Error::msg(e.to_string()))
    }
}

impl MacroLog {
    pub fn from_env() -> Result<Self> {
        let db = std::env::var_os("MACROMCP_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|| "macromcp.sqlite".into());
        let timezone = std::env::var("MACROMCP_TIMEZONE")
            .unwrap_or_else(|_| "Europe/Amsterdam".into())
            .parse()
            .map_err(|_| {
                anyhow::anyhow!("Invalid MACROMCP_TIMEZONE. Use an IANA timezone name.")
            })?;
        Ok(Self { db, timezone })
    }
    fn initialize_schema(&self) -> Result<()> {
        let mut connection = self.conn()?;
        connection.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS entries(id INTEGER PRIMARY KEY AUTOINCREMENT, date TEXT NOT NULL, food TEXT NOT NULL, kcal REAL NOT NULL, protein REAL NOT NULL, carbs REAL NOT NULL, fat REAL NOT NULL);
            CREATE INDEX IF NOT EXISTS entries_date ON entries(date);")?;
        usual::init(&connection)?;
        diary::init(&connection)?;
        drinks::init(&connection)?;
        meals::init(&mut connection)?;
        goals::init(
            &connection,
            &chrono::Utc::now()
                .with_timezone(&self.timezone)
                .date_naive()
                .to_string(),
        )?;
        products::init(&connection)?;
        plans::init(&connection)?;
        recipes::init(&connection)?;
        suggestions::init(&connection)?;
        Ok(())
    }
    pub fn conn(&self) -> rusqlite::Result<Connection> {
        let c = Connection::open(&self.db)?;
        c.pragma_update(None, "foreign_keys", true)?;
        c.busy_timeout(Duration::from_secs(5))?;
        Ok(c)
    }
}
