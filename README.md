# MacroMCP

A single-user Rust MCP server for a food diary backed by SQLite. Build with `cargo build --release`. Configure a stdio MCP client to launch the absolute path to `target/release/macromcp` and set `MACROMCP_DB` to an absolute, writable database path. The default is `macromcp.sqlite` in the working directory.

Use `log_food` with a calendar date, food name and portion totals in kcal and grams of protein, carbs and fat. Use `list_entries` for an inclusive date range and `delete_entry` to remove an entry by ID.
