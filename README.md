# MacroMCP

A single-user Rust MCP server for a food diary backed by SQLite. Build with `cargo build --release`. Configure a stdio MCP client to launch the absolute path to `target/release/macromcp` and set `MACROMCP_DB` to an absolute, writable database path. The default is `macromcp.sqlite` in the working directory.

Use `log_food` with a calendar date, food name and portion totals in kcal and grams of protein, carbs and fat. Use `list_entries` for an inclusive date range and `delete_entry` to remove an entry by ID.

Search with `search_products` (for example, `kwark`). Netherlands-tagged matches rank first among worldwide hits. Normalized search results stay fresh for 24 hours and are available stale on upstream failure. Use `log_product` with a returned barcode, date and grams to record a portion from the stored label offline. Missing label values require manual entry. Product data from [Open Food Facts](https://world.openfoodfacts.org/data), licensed under ODbL.

Use `list_recipes` and `get_recipe` to browse. `save_recipe` creates a recipe or edits its ingredients, servings and instructions using the latest revision. Keep ingredient keys stable across edits. `share_recipe` exports a portable recipe that a recipient can import directly with `save_recipe`.

Agents can use the `healthy_suggestions` MCP prompt to ask about preferences and search for suitable options. Save ideas and their sources with `save_suggestion`, optionally linking an ingredient key. Retrieve them with `list_suggestions`, edit by ID or remove with `delete_suggestion`. Shared recipe exports omit these private notes.
