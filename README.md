# MacroMCP 🥣

“Log 150 g of AH magere kwark for breakfast. How much protein do I have left today?”

MacroMCP gives your agent a food diary it can read and write. Tell it what you ate or drank, save a recipe you cook often, or turn next week’s meals into a shopping list. Both MCP transports, OAuth, and the server-rendered diary run on [Laravel Rust](https://laravel.com/rust). MacroMCP keeps one personal diary in SQLite and serves MCP clients over stdio or Streamable HTTP. Your agents and the hosted dashboard see the same entries when they use the same database.

**[Set up MacroMCP](SETUP.md)** · **[Browse the MCP tools](docs/TOOLS.md)**

## From barcode to breakfast

1. Ask your agent to find the kwark. It searches Open Food Facts worldwide, ranks matches from your preferred country first (the Netherlands by default; ask your agent to change it), and can look up the exact barcode from your pot.
2. Tell it how much you ate. A label with 52 kcal and 9 g of protein per 100 g gives **78 kcal and 13.5 g of protein** for a 150 g portion. MacroMCP saves those totals with the entry. If the label is incomplete, your agent can ask for the package values and save a personal label.
3. Give it a meal label, or let it ask. An 08:45 entry can prompt “Was this breakfast?” Your answer updates the same entry. If you say “Actually, it was 200 g,” the agent can correct the portion in place.
4. Ask how today is going. Set your own kcal, protein, carbs, fat or fluid targets. The dashboard opens on **Today** with recorded totals and remaining amounts. Entries still count after you reach a goal.

Product search results are usually fresh for 24 hours. Previous results can be served when search is unavailable, and stored barcodes can be logged offline. Contains data from [Open Food Facts](https://world.openfoodfacts.org/data), available under the [Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/). See the [data notices](DATA-NOTICES.md) for attribution and redistribution.

## From recipe to shopping list 🛒

“Save this soup as four servings. Plan two servings for Tuesday dinner and tell me what to buy.”

A recipe holds ingredients, quantities, yield and instructions. Your agent can preview nutrition, show which ingredient still needs a weight, and save ideas alongside the recipe. Share a recipe as portable JSON or keep a suggested ingredient swap in your private notes.

Scheduling freezes the recipe revision and nutrition. If you change the soup tomorrow, Tuesday’s plan keeps the original. The shopping list scales ingredients to planned servings. When dinner is over, log the servings you actually ate. Deleting that diary entry reopens the plan.

## A week at a glance

Switch the dashboard to **Week** for daily energy and fluids, totals by meal, planned meals and the food log. Mark a day complete through your agent when you’re finished recording it. Weekly totals include everything you recorded. Completed-day averages let you compare Monday–Sunday periods even when you only logged breakfast on one of the days.

For installation, Docker, Dokploy and agent login, see the [setup guide](SETUP.md). For exact inputs, units, retry behavior and the healthy-suggestions prompt, see the [tool reference](docs/TOOLS.md).
