# MacroMCP tool reference

Use this guide to choose a tool, build its arguments, and understand what changes in the diary. All dates use `YYYY-MM-DD`. A date range takes `start` and `end` and includes both days. A nutrition object contains four nonnegative numbers — `kcal`, `protein_g`, `carbs_g` and `fat_g`. The calling tool determines whether those numbers describe a portion or a label.

## Products and labels

| Tool | How it works and when to use it |
| --- | --- |
| `get_product_country` | Call with no arguments to see the effective search country. |
| `set_product_country` | Send a two-letter code such as `{"country":"BE"}` to save a diary-wide preference across restarts. |
| `search_products` | Pass a `query` such as `AH volle kwark`. Searches worldwide, including retailer-aware matching for AH, and ranks hits tagged for your saved country first. Returns products with barcodes and label data. Missing nutrients can be null. A measured zero is a valid value. |
| `lookup_product` | Pass `barcode` as a string to preserve leading zeros. Reads the effective cached label or fetches the barcode from Open Food Facts. Use this when the user has the package in hand. |
| `save_product_label` | Supply `barcode`, `name` and `label` with either a `per100g` or `per100ml` nutrition object. Use package values to fill a gap or correct future calculations. The personal label takes precedence while the upstream record stays available. |
| `remove_product_label` | Pass `barcode` to remove its personal override. Future reads use the upstream product when available. Previously logged portions retain their recorded totals. |
| `recent_products` | Pass `{}`, or filter by `meal` and set `limit` (1–100, default 20). Returns each previously logged barcode with its latest quantity, unit, date and use count. Useful for “my usual kwark portion.” Manual entries without a barcode do not appear. |

Public displays of Open Food Facts results should carry the returned `attribution.notice`, `source_url` and `license_url`. Search responses include catalogue credit even when an individual label has a personal override. [Data notices](../DATA-NOTICES.md)

Label input uses `per100g` or `per100ml`. Product lookup output uses `per_100g` or `per_100ml`. For example, the arguments for saving a package label are:

```json
{"barcode":"8718796113935","name":"AH Magere Franse kwark","label":{"per100g":{"kcal":52,"protein_g":9,"carbs_g":4,"fat_g":0}}}
```

## Recording and correcting a meal

| Tool | How it works and when to use it |
| --- | --- |
| `log_food` | Supply `date`, `food` and all four nutrition fields directly as totals for the portion eaten. Returns an entry ID and, when goals are set, daily progress. Use it for a weighed or packaged portion whose totals you already know. |
| `log_product` | Supply `date`, `barcode` and positive `grams`. Resolves the product and scales its per-100-g label to the portion. For a volume-based label, use `log_drink`. An incomplete label needs confirmed values before the portion can be logged. |
| `list_entries` | Pass a date range to retrieve food entry IDs, names, meal labels and nutrient totals. This is how an agent finds the exact entry to correct. |
| `correct_entry` | Supply the food entry `id` and either `amount` or a complete `nutrition` object. An amount replaces the measured quantity in its original unit (g, mL or servings) and rescales totals. For manual entries, send replacement portion totals. Returns recalculated progress. |
| `set_entry_meal` | Supply food entry `id` and `meal` to assign breakfast, lunch, dinner or snack. Use `unlabeled` to clear it. This updates the entry the user already logged. |
| `delete_entry` | Supply a food entry `id` and check the returned deletion count. Deleting the food entry of a nutritional drink also removes its linked drink. Deleting a planned meal’s diary entry reopens its plan. |
| `get_meal_summary` | Pass a date range to group entry counts, kcal and macro grams by meal. Entries awaiting a label appear together as unlabeled so their nutrition still counts. |

**Meal-time hints.** For food or product logs, supply a known `meal` directly. Otherwise, an optional `local_time` such as `08:45` helps the agent ask a specific follow-up. The suggested windows are 06:00–09:59 for breakfast, 12:00–13:59 for lunch and 18:00–20:59 for dinner. Other times prompt an open question. Same-day entries can use the diary clock. Backdated entries without a time prompt an open question. Apply the answer with `set_entry_meal`.

**Retrying writes.** Food, product, recipe, drink, usual-meal and planned-meal logs, scheduling, and entry corrections accept an optional `request_id`. Reuse it with identical arguments when retrying the same operation. A different payload under the same key returns an error. Give a genuinely new portion its own key.

## Drinks and fluids 💧

| Tool | How it works and when to use it |
| --- | --- |
| `log_drink` | Supply `date`, `drink` and positive `volume_ml`. Returns a drink ID and running fluid total. To count nutrients too, supply either a `label` or a cached `barcode`, optionally with `meal`. A per-100-g label also requires actual `grams` because volume alone cannot establish weight. The response includes the linked food entry. |
| `list_drinks` | Pass a date range for individual drink IDs and volumes, totals by day, and the period total in mL. Plain water appears here even without a nutrition entry. |
| `delete_drink` | Pass the drink’s `id` from the drink log. The linked food entry, when present, is removed in the same operation so both fluid and nutrient totals reflect the deletion. |

## Goals and reviews

| Tool | How it works and when to use it |
| --- | --- |
| `set_daily_goals` | Send a `goals` object with any of `kcal`, `protein_g`, `carbs_g`, `fat_g` or `fluid_ml`. Omit a metric to preserve it or use null to remove it. Optional `effective_date` defaults to today in the diary timezone. Date-effective changes preserve earlier comparisons. |
| `get_daily_progress` | Pass `date` to see consumed totals and goals in effect that day. Configured metrics show `below`, `reached` or `over`, with amounts remaining or over. These statuses are feedback and allow continued logging. |
| `set_day_complete` | Send `date` and `complete: true` when recording is finished. Send false to reopen it. Completion is explicit so a lightly logged day can be distinguished from a finished day with low intake. |
| `get_weekly_review` | Pass any `date` in the desired Monday–Sunday week. Returns that week and the previous one, with complete, partial and empty days. Totals include all entries. Averages use completed days, and per-metric goal counts include only completed days with a known target. |

## Recipes, sharing and private suggestions

| Tool | How it works and when to use it |
| --- | --- |
| `save_recipe` | Send a `recipe` with `title`, positive integer `servings`, `instructions` and an `ingredients` array. Each ingredient needs a unique stable `key`, `name` and text `amount`. Optional `grams`, `barcode` or `per_100g` support nutrition calculations. To edit, include the recipe’s `id` and latest `revision` alongside the revised recipe to protect concurrent edits. |
| `list_recipes` | Call with no arguments to browse titles, IDs and revisions. Use the returned ID to open a recipe. |
| `get_recipe` | Supply `id` to load the full recipe and revision before cooking or editing. If another agent saved a newer revision, read it again before submitting your edits. |
| `preview_recipe` | Pass `id` for per-serving nutrition and a list of missing ingredient measurements or labels. It totals weighed ingredients using their supplied per-100-g nutrition or cached barcode, then divides by recipe yield. |
| `log_recipe` | Supply recipe `id`, `date` and positive `servings`. Optional `meal` and `local_time` work for this entry too. Saves portion totals from the current revision. If nutrition is incomplete, it returns the missing inputs before writing an entry. |
| `share_recipe` | Pass `id` to export a portable recipe object. Send that object to a recipient who can pass it directly to `save_recipe`. Diary entries and private suggestion notes are excluded from the export. |
| `suggest_recipe_portions` | Supply `date` and optionally `meal` to compare saved recipes with remaining kcal and protein goals. Tries 0.5–2 servings in half-serving steps and returns up to five suggestions. A negative kcal balance shows how far a portion would exceed the goal. Recipes with incomplete nutrition appear separately. |
| `save_suggestion` | Send `recipe_id`, `text`, and optionally `ingredient_key` and `source` (URL or barcode). Add the suggestion’s `id` to edit it. Use notes to keep a possible swap alongside its ingredient until the user chooses to change the recipe. |
| `list_suggestions` | Pass the **recipe** `id` to read its saved ideas, sources and ingredient links. Move or delete an attached suggestion before removing its ingredient key. |
| `delete_suggestion` | Pass the **suggestion** `id` to remove that note from the recipe. |

The **`healthy_suggestions` prompt** guides the agent to ask whether the user wants ideas, then ask about preferences, allergies and ingredients on hand. With permission, the agent searches for options, checks labels and offers to save a suggestion. The user decides whether the recipe itself changes.

## Usual meals

| Tool | How it works and when to use it |
| --- | --- |
| `save_usual_meal` | Supply a `name`, default `meal` and `items` object keyed by names such as `oats` or `tea`. Each item has a `type` of product (barcode and grams), food (name and portion nutrition) or drink (name and mL in `volume_ml`). Saving the same name replaces the template. |
| `list_usual_meals` | Call with no arguments to inspect templates, item keys and default portions. Use these keys for one-off adjustments. |
| `log_usual_meal` | Supply template `name` and `date`. Optional `multipliers` such as `{"oats":0.5,"tea":0}` halve the oats and skip the tea for this meal. All items are recorded together and the template keeps its defaults. |

## Planning and shopping

| Tool | How it works and when to use it |
| --- | --- |
| `schedule_recipe` | Supply `recipe_id`, `date`, `meal` and positive `servings`. Returns a `plan_id` and freezes the recipe revision, ingredients and nutrition. Scheduling creates a pending plan, so diary totals change only when you log what you ate. |
| `list_planned_meals` | Pass a date range to see servings, revision and status (`pending`, `logged` or `cancelled`). A logged plan includes its linked diary entry ID. |
| `reschedule_planned_meal` | Supply `plan_id` and the desired `date`, `meal` and `servings`. Updates a pending plan while retaining its saved recipe revision. |
| `cancel_planned_meal` | Supply `plan_id` to cancel an unlogged plan. It remains visible in plan history and drops out of the shopping list. |
| `get_shopping_list` | Pass a date range to combine pending plans. Weighed ingredients scale by planned servings divided by recipe yield. Matching barcodes combine, and ingredients without barcodes group by normalized name. Free-text quantities stay separate with their source and multiplier so “one bunch” retains its meaning. |
| `log_planned_meal` | Supply `plan_id` and optionally `actual_servings`. Logs the saved nutrition once, even if an agent retries with another key. If the snapshot is incomplete, correct the recipe or label and schedule a new snapshot. Deleting the linked diary entry makes the original plan pending again. |

[Back to MacroMCP](../README.md) · [Setup and troubleshooting](../SETUP.md)
