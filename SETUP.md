# Set up MacroMCP 🔌

Choose how your agent will reach the diary. A local agent can launch the binary over stdio. To use the dashboard or connect a remote agent, run the HTTP server. Both modes use SQLite. Point them at the same database file if you want to share a diary.

## Upgrading from 0.1 or 0.2

Rebuild the binary or Docker image and restart it with your existing database path or Compose volume. Version 0.3 boots both stdio and HTTP through Laravel Rust. The binary includes the dashboard and OAuth templates. It uses the same SQLite schema, environment variables, MCP URL and OAuth credentials. Browser login sessions live in memory, so sign in again after a restart.

## Local agent over stdio

From a checkout with Rust 1.100 installed (the version used by the Docker build), build the binary:

```sh
cargo build --release --locked
```

Add the command to your MCP client. For clients that accept an `mcpServers` configuration, replace both example paths with absolute paths on your machine. Choose an existing writable parent directory for the database.

```json
{
  "mcpServers": {
    "macromcp": {
      "command": "/absolute/path/to/MacroMCP/target/release/macromcp",
      "env": {
        "MACROMCP_DB": "/absolute/path/to/diary/macromcp.sqlite",
        "MACROMCP_TIMEZONE": "Europe/Amsterdam"
      }
    }
  }
}
```

The client starts MacroMCP with no arguments. Filesystem access grants access to the diary. Ask the agent to list your recipes to check the connection. An empty list is a valid first result.

## Dashboard on your computer

For a fresh checkout, copy the example and generate a secret. If you already have a private `.env`, keep it and edit it in place.

```sh
cp -n .env.example .env
openssl rand -hex 32
```

Paste the generated value after `MACROMCP_SECRET=` in `.env`. Keep the file private. Leave `MACROMCP_DOMAIN` empty for local use.

| Run from the repository root | Open in your browser | Diary storage |
| --- | --- | --- |
| `cargo run --locked -- serve` | `http://127.0.0.1:8080` | `macromcp.sqlite` in the working directory, unless you set `MACROMCP_DB` |
| `docker compose up -d --build` | `http://127.0.0.1:8787` | Named volume `app_data`, mounted at `/data` |

Sign in with the secret. The dashboard session lasts 12 hours. Visit `/health` on the same origin to check that the server is reachable. With Compose, `docker compose ps` shows health and `docker compose logs macromcp` shows startup errors.

## Deploy with Dokploy

1. Create a Compose service for this repository on `main`. Select `compose.dokploy.yaml`.
2. Set `MACROMCP_SECRET` and set `MACROMCP_DOMAIN` to your public hostname, such as `diary.example.org`. Use the hostname alone. Point its DNS record at the Dokploy host.
3. Deploy. The service joins the external `dokploy-network`. Its Traefik labels request HTTPS and route the hostname to port 8080 inside the container.
4. Visit `https://diary.example.org/health`, then sign in at `/`. Keep the Compose project name stable across redeployments so the service reuses its diary volume.

## Connect a hosted agent

Give the client your dashboard origin followed by `/mcp`, for example `http://127.0.0.1:8787/mcp` for local Docker. A remotely hosted client needs a reachable HTTPS address.

- **OAuth** — Choose OAuth in the client. It discovers the endpoints and registers its callback. Sign in to the dashboard if prompted, review the client and callback, then choose **Allow access**. Each approved agent gets full diary read/write access. Use **Connected agents → Disconnect** to revoke one agent. Access tokens last one hour and rotating refresh tokens last 30 days.
- **Bearer authentication** — For a client that accepts custom headers, set `Authorization: Bearer <MACROMCP_SECRET>` in its secret store. It uses the shared server secret. To rotate it, update the server environment, restart or recreate the service, and update clients that use the header. Rotation also invalidates existing sessions and issued OAuth tokens.

## Configuration and troubleshooting

| Setting | When to change it |
| --- | --- |
| `MACROMCP_COUNTRY` | Default product search country (two-letter code, default `NL`). A saved MCP setting takes precedence. |
| `MACROMCP_DB` | Set an absolute SQLite path for native or stdio use. Compose supplies `/data/macromcp.sqlite`. If your diary looks empty after switching launch methods, check this path and the mounted volume. |
| `MACROMCP_TIMEZONE` | Defaults to `Europe/Amsterdam`. Use an IANA timezone for the diary’s “today,” effective goal dates and meal-time suggestions. |
| `MACROMCP_SECRET` | Required for HTTP mode. Use a random secret of at least 32 characters with no surrounding whitespace. |
| `MACROMCP_BIND` | Native HTTP defaults to `127.0.0.1:8080`. Compose sets the container listener to `0.0.0.0:8080`. |
| `MACROMCP_PORT` | Changes the local Compose host port from 8787. Compose also updates the advertised loopback origin. |
| `MACROMCP_DOMAIN` | Set the public HTTPS hostname behind your reverse proxy. MacroMCP uses it for the public origin, secure cookies and host validation. |
| `MACROMCP_ORIGIN` | For a custom loopback mapping without a domain, set the exact HTTP origin the client uses. If local OAuth fails, check the hostname and port against the client URL. |

Once connected, try the [breakfast walkthrough](README.md#from-barcode-to-breakfast) or open the [tool reference](docs/TOOLS.md).
