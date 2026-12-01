# MacroMCP

A single-user Rust MCP server for a food diary backed by SQLite. Build with `cargo build --release`. Configure a stdio MCP client to launch the absolute path to `target/release/macromcp` and set `MACROMCP_DB` to an absolute, writable database path. The default is `macromcp.sqlite` in the working directory.

Use `log_food` with a calendar date, food name and portion totals in kcal and grams of protein, carbs and fat. Use `list_entries` for an inclusive date range and `delete_entry` to remove an entry by ID.

Search with `search_products` (for example, `kwark`). Netherlands-tagged matches rank first among worldwide hits. Normalized search results stay fresh for 24 hours and are available stale on upstream failure. Use `log_product` with a returned barcode, date and grams to record a portion from the stored label offline. Missing label values require manual entry. Product data from [Open Food Facts](https://world.openfoodfacts.org/data), licensed under ODbL.

Use `list_recipes` and `get_recipe` to browse. `save_recipe` creates a recipe or edits its ingredients, servings and instructions using the latest revision. Keep ingredient keys stable across edits. `share_recipe` exports a portable recipe that a recipient can import directly with `save_recipe`.

Agents can use the `healthy_suggestions` MCP prompt to ask about preferences and search for suitable options. Save ideas and their sources with `save_suggestion`, optionally linking an ingredient key. Retrieve them with `list_suggestions`, edit by ID or remove with `delete_suggestion`. Shared recipe exports omit these private notes.

## Hosted login and MCP

Set `MACROMCP_SECRET` in a private `.env` in the working directory. Generate a value with `openssl rand -hex 32`. Run `cargo run -- serve` and open http://127.0.0.1:8080. Enter the secret to sign in for 12 hours. Configure Streamable HTTP MCP clients with the URL ending in `/mcp` and the header `Authorization: Bearer <MACROMCP_SECRET>`. Store the value in the client's secret store. Restart after secret rotation to invalidate existing sessions. The local stdio command uses filesystem access. Set `MACROMCP_DOMAIN` to the public HTTPS hostname behind your reverse proxy to enable secure cookies and MCP host validation.

## Docker and Dokploy

Local Docker reads the secret from the repository's ignored `.env`. Run `docker compose up -d --build`, then open http://127.0.0.1:8787. The named `app_data` volume holds the food diary, recipes, suggestions and product cache across container rebuilds.

For Dokploy, create a Compose service from this repository on `main` and select `compose.dokploy.yaml`. Set `MACROMCP_DOMAIN` to your DNS hostname and `MACROMCP_SECRET` to your generated secret in the service environment. Point DNS at the Dokploy host and deploy. The service joins the external `dokploy-network`; Traefik serves HTTPS on that hostname and forwards to port 8080. Check `/health`, sign in at `/` and configure your MCP client at `https://YOUR_HOST/mcp`. Keep the Compose project name stable so redeployments reuse its volume.

### Connect an agent with OAuth

Give your OAuth-capable MCP client the hosted URL ending in `/mcp` and choose OAuth. The client discovers the endpoints and dynamically registers a callback. In the browser, sign in with your dashboard secret if prompted, review the agent and callback, then choose **Allow access**. The agent receives its own credentials for full read/write MCP access. Choosing **Decline** returns control to the agent without a grant.

MacroMCP supports authorization code with S256 PKCE for public and confidential clients. Access tokens last one hour. Refresh tokens rotate on use and expire after 30 days. Credentials survive container restarts in SQLite; rotating the dashboard secret invalidates issued tokens. Use the configured HTTPS hostname in Dokploy, or the exact loopback URL printed in the local setup instructions. For a custom local port mapping set `MACROMCP_ORIGIN` to its external loopback origin.

Open **Connected agents** in the dashboard to review approved clients and their callbacks. **Disconnect** invalidates the selected client’s access tokens, refresh tokens and pending approvals immediately. The client can request fresh consent later.

### Daily calorie and macro goals

Ask your agent to set a daily calorie, protein, carbohydrate or fat goal. For example, calling `set_daily_goals` with `{"goals":{"kcal":2000,"protein_g":120}}` sets those two targets. Omit a metric to keep its value or send `null` to remove its target. Goals belong to this single-user diary and apply across its connected agents.

With a goal configured, both `log_food` and `log_product` return the entry ID and `daily_progress` for the entry’s calendar date. Each configured metric reports its target, status (`below`, `reached`, or `over`), amount remaining and amount over. Logging continues after a target is exceeded. Use `get_daily_progress` with `{"date":"2026-11-30"}` to check totals at any time. It compares the selected day with your current goals, including after edits or deletions.

### Meal insights

Pass an optional `meal` (`breakfast`, `lunch`, `dinner` or `snack`) when calling `log_food` or `log_product`. Use `set_entry_meal` with an entry ID to correct a label, or use `unlabeled` to clear it. Ask “How much protein did I log at breakfast this week?” and your agent can call `get_meal_summary` with the inclusive start and end dates. It returns the number of entries, calories and grams of each macro for each meal represented. The dashboard shows the same breakdown for the selected week. Older entries count toward the unlabeled group and daily goals.

Both food logging tools accept an optional local eating time (`local_time`, HH:MM). If the meal label is omitted, the response asks the agent to confirm breakfast (06:00–09:59), lunch (12:00–13:59), or dinner (18:00–20:59). Other times prompt an open question including snack. Same-day entries without a time use the diary clock; backdated entries without a time prompt an open question. The agent applies the answer to the existing entry with `set_entry_meal`. Explicit labels, including `unlabeled`, skip the prompt. Set `MACROMCP_TIMEZONE` to an IANA timezone; the default is Europe/Amsterdam.

### Drinks and fluids

Ask your agent to log a drink, for example 250 mL of water. `log_drink` takes the diary date, beverage name and `volume_ml` and returns the running daily total. `list_drinks` returns the entries and daily and period totals for an inclusive date range. Use `delete_drink` to remove a mistaken entry by its drink ID. The dashboard shows daily fluid volumes and the selected week’s total. Include its label or cached barcode to count beverage nutrition in the same operation.

Recipe ingredients accept optional grams and per_100g nutrition. preview_recipe uses a supplied label or a cached barcode and identifies ingredients that still need measurements.

Use log_recipe with the recipe ID, diary date and number of servings. It snapshots portion totals and supports meal labels and daily goal feedback.

Supply an optional stable request_id on food, recipe, product or drink logs to replay the original result safely. correct_entry rescales measured portions by absolute amount or accepts replacement nutrition totals for any food entry.

log_drink accepts label.per100ml or label.per100g containing kcal, protein_g, carbs_g and fat_g, or a cached barcode. A weight-based label requires measured grams. Drink and nutrition entries are linked for corrections and deletion.

The dashboard opens on Today in the diary timezone. Switch to Week for historical totals. Set fluid_ml with set_daily_goals to see remaining fluids alongside calories and macros.

Save named combinations with save_usual_meal, inspect them with list_usual_meals and use log_usual_meal with optional per-item multipliers. Items are logged together and the saved defaults survive one-off changes.

suggest_recipe_portions ranks up to five saved recipes for a date, optionally by meal. It tries half to two servings in half-serving steps, prioritizes staying within calories, then minimizes calorie distance and protein shortfall relative to configured goals. Signed balances show what would remain. Recipes with missing nutrition are listed separately.

## Planning meals with an agent

Use `schedule_recipe` with a recipe ID, date, meal and serving count. The plan saves that revision’s ingredients and nutrition. Use `list_planned_meals`, `reschedule_planned_meal` and `cancel_planned_meal` to manage the calendar. The dashboard shows scheduled meals for the selected day or week.

`get_shopping_list` combines weighed ingredients for pending plans over a date range. Quantities such as “one bunch” keep their original wording and show the recipe multiplier. When you eat a planned meal, call `log_planned_meal` with its plan ID and optionally the servings actually eaten. Deleting its diary entry reopens the plan. If the saved nutrition is incomplete, correct the recipe or label and schedule a new snapshot.

Use `lookup_product` for direct barcode lookup and `recent_products` to recall a previous portion. Personal labels saved with `save_product_label` take precedence over Open Food Facts until removed with `remove_product_label`.

Daily goals take an optional `effective_date`. Mark a finished day using `set_day_complete`. The Week view and `get_weekly_review` compare Monday–Sunday periods. Weekly totals include partial days. Averages use completed days, and goal counts use the targets in effect on those dates.
