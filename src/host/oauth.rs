use super::*;
use axum::{
    Json,
    extract::{OriginalUri, Query},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rusqlite::OptionalExtension;
use url::Url;

fn random() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}
fn digest(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(value.as_bytes()))
}
pub(super) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn problem(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error":code}))).into_response()
}
fn db_error(e: rusqlite::Error) -> Response {
    eprintln!("OAuth database error: {e}");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}
fn client_redirect(s: &str) -> bool {
    Url::parse(s).is_ok_and(|u| {
        u.has_host()
            && u.fragment().is_none()
            && u.username().is_empty()
            && u.password().is_none()
            && (u.scheme() == "https"
                || (u.scheme() == "http"
                    && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
    })
}
pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS oauth_clients(id TEXT PRIMARY KEY,name TEXT NOT NULL,redirects TEXT NOT NULL,method TEXT NOT NULL,secret TEXT NOT NULL,used INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS oauth_grants(key TEXT PRIMARY KEY,kind TEXT NOT NULL,client TEXT NOT NULL,expires INTEGER NOT NULL,data TEXT NOT NULL);")?;
    Ok(())
}
impl Auth {
    fn resource(&self) -> String {
        format!("{}/mcp", self.origin)
    }
    fn db(&self) -> rusqlite::Result<Connection> {
        let c = Connection::open(&self.path)?;
        c.busy_timeout(Duration::from_secs(5))?;
        Ok(c)
    }
    fn session<'a>(&self, h: &'a HeaderMap) -> Option<&'a str> {
        cookie(h).filter(|t| {
            self.sessions
                .lock()
                .unwrap()
                .get(*t)
                .is_some_and(|e| *e > Instant::now())
        })
    }
    // Bind stored credentials to both this installation's secret and its canonical resource.
    fn key(&self, t: &str) -> String {
        let mut h = Sha256::new();
        h.update(self.secret_hash);
        h.update(self.resource());
        h.update([0]);
        h.update(t);
        hex::encode(h.finalize())
    }
    pub(super) fn access(&self, t: &str) -> bool {
        t.len()==43 && self.db().and_then(|c|c.query_row("SELECT EXISTS(SELECT 1 FROM oauth_grants WHERE key=? AND kind='access' AND expires>unixepoch())",[self.key(t)],|r|r.get(0))).unwrap_or(false)
    }
}
async fn protected(a: Inject<Auth>) -> Json<Value> {
    Json(
        json!({"resource":a.resource(),"authorization_servers":[a.origin],"scopes_supported":["mcp"]}),
    )
}
async fn metadata(a: Inject<Auth>) -> Json<Value> {
    let o = &a.origin;
    Json(
        json!({"issuer":o,"authorization_endpoint":format!("{o}/oauth/authorize"),"token_endpoint":format!("{o}/oauth/token"),"registration_endpoint":format!("{o}/oauth/register"),"code_challenge_methods_supported":["S256"],"response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],"token_endpoint_auth_methods_supported":["none","client_secret_basic","client_secret_post"],"scopes_supported":["mcp"]}),
    )
}
#[derive(Deserialize)]
struct Registration {
    client_name: Option<String>,
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
}
async fn register(a: Inject<Auth>, Json(r): Json<Registration>) -> Response {
    let method = r
        .token_endpoint_auth_method
        .as_deref()
        .unwrap_or("client_secret_basic");
    let name = r.client_name.as_deref().unwrap_or("MCP client");
    if name.len() > 160
        || !matches!(
            method,
            "none" | "client_secret_basic" | "client_secret_post"
        )
        || r.redirect_uris.is_empty()
        || r.redirect_uris.len() > 8
        || !r
            .redirect_uris
            .iter()
            .all(|u| u.len() <= 2048 && client_redirect(u))
    {
        return problem("invalid_client_metadata");
    }
    let id = random();
    let secret = random();
    let result = (|| -> rusqlite::Result<usize> {
        let c = a.db()?;
        c.execute(
            "DELETE FROM oauth_clients WHERE used < unixepoch()-2592000",
            [],
        )?;
        c.execute("INSERT INTO oauth_clients SELECT ?,?,?,?,?,unixepoch() WHERE (SELECT count(*) FROM oauth_clients)<4096",params![id,name,json!(r.redirect_uris).to_string(),method,digest(&secret)])
    })();
    match result {
        Err(e) => db_error(e),
        Ok(0) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Ok(_) => {
            let mut body = json!({"client_id":id,"client_name":name,"redirect_uris":r.redirect_uris,"token_endpoint_auth_method":method,"grant_types":["authorization_code","refresh_token"],"response_types":["code"]});
            if method != "none" {
                body["client_secret"] = json!(secret);
                body["client_secret_expires_at"] = json!(0)
            }
            (StatusCode::CREATED, Json(body)).into_response()
        }
    }
}
#[derive(Deserialize, serde::Serialize)]
struct Authorization {
    client_id: String,
    redirect_uri: String,
    response_type: String,
    code_challenge: String,
    code_challenge_method: String,
    state: Option<String>,
    resource: Option<String>,
    scope: Option<String>,
}
fn store(
    c: &Connection,
    a: &Auth,
    kind: &str,
    client: &str,
    seconds: i64,
    data: &str,
) -> rusqlite::Result<String> {
    let token = random();
    c.execute(
        "INSERT INTO oauth_grants VALUES(?,?,?,unixepoch()+?,?)",
        params![a.key(&token), kind, client, seconds, data],
    )?;
    Ok(token)
}
async fn authorize(
    a: Inject<Auth>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<Authorization>,
) -> Response {
    let result = (|| -> rusqlite::Result<Response> {
        let c = a.db()?;
        let client: Option<(String, String)> = c
            .query_row(
                "SELECT name,redirects FROM oauth_clients WHERE id=?",
                [&q.client_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((name, redirects)) = client else {
            return Ok(problem("invalid_client"));
        };
        if !serde_json::from_str::<Vec<String>>(&redirects)
            .unwrap_or_default()
            .contains(&q.redirect_uri)
            || q.response_type != "code"
            || q.code_challenge_method != "S256"
            || URL_SAFE_NO_PAD
                .decode(&q.code_challenge)
                .map_or(true, |v| v.len() != 32)
            || q.resource.as_ref().is_some_and(|v| v != &a.resource())
            || q.scope.as_deref().is_some_and(|s| s != "mcp")
        {
            return Ok(problem("invalid_request"));
        }
        let Some(session) = a.session(&headers) else {
            let target = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("resume", &uri.to_string())
                .finish();
            return Ok(Html(include_str!("../login.html").replace(
                "action=\"/login\"",
                &format!("action=\"/login?{}\"", escape(&target)),
            ))
            .into_response());
        };
        c.execute("DELETE FROM oauth_grants WHERE expires<=unixepoch()", [])?;
        let pending = store(
            &c,
            &a,
            "consent",
            &q.client_id,
            600,
            &json!({"session":digest(session),"request":q}).to_string(),
        )?;
        let html = format!(
            "<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><title>Authorize agent · MacroMCP</title><main style='max-width:34rem;margin:12vh auto;padding:1rem;font:18px system-ui'><h1>Connect this agent?</h1><p><strong>{}</strong> requests access to read and change your food diary, recipes and suggestions.</p><p>Callback: <code>{}</code></p><form method=post action='/oauth/consent'><input type=hidden name=ticket value='{pending}'><button name=decision value=allow>Allow access</button> <button name=decision value=deny>Decline</button></form></main>",
            escape(&name),
            escape(&q.redirect_uri)
        );
        Ok(Html(html).into_response())
    })();
    result.unwrap_or_else(db_error)
}
#[derive(Deserialize)]
struct Consent {
    ticket: String,
    decision: String,
}
async fn consent(a: Inject<Auth>, headers: HeaderMap, Form(f): Form<Consent>) -> Response {
    let Some(session) = a.session(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let result = (|| -> rusqlite::Result<Response> {
        let mut c = a.db()?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let raw:Option<String>=tx.query_row("SELECT data FROM oauth_grants WHERE key=? AND kind='consent' AND expires>unixepoch()",[a.key(&f.ticket)],|r|r.get(0)).optional()?;
        let Some(data) = raw.and_then(|r| serde_json::from_str::<Value>(&r).ok()) else {
            return Ok(problem("invalid_request"));
        };
        if data["session"] != digest(session) {
            return Ok(problem("invalid_request"));
        }
        let Ok(q) = serde_json::from_value::<Authorization>(data["request"].clone()) else {
            return Ok(problem("invalid_request"));
        };
        let mut dest = Url::parse(&q.redirect_uri).expect("validated redirect");
        tx.execute("DELETE FROM oauth_grants WHERE key=?", [a.key(&f.ticket)])?;
        if f.decision == "allow" {
            let code = store(
                &tx,
                &a,
                "code",
                &q.client_id,
                120,
                &json!({"redirect":q.redirect_uri,"challenge":q.code_challenge}).to_string(),
            )?;
            dest.query_pairs_mut().append_pair("code", &code);
        } else {
            dest.query_pairs_mut().append_pair("error", "access_denied");
        }
        if let Some(state) = q.state {
            dest.query_pairs_mut().append_pair("state", &state);
        }
        tx.commit()?;
        Ok(Redirect::to(dest.as_str()).into_response())
    })();
    result.unwrap_or_else(db_error)
}
#[derive(Deserialize)]
struct Token {
    grant_type: String,
    client_id: Option<String>,
    client_secret: Option<String>,
    code: Option<String>,
    refresh_token: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    resource: Option<String>,
}
async fn token(a: Inject<Auth>, headers: HeaderMap, Form(f): Form<Token>) -> Response {
    let basic = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|v| STANDARD.decode(v).ok())
        .and_then(|v| String::from_utf8(v).ok());
    let creds = basic.as_deref().and_then(|v| v.split_once(':'));
    let (id, secret, method) = match creds {
        Some((id, s))
            if f.client_secret.is_none() && f.client_id.as_deref().is_none_or(|v| v == id) =>
        {
            (id, s, "client_secret_basic")
        }
        None if !headers.contains_key(header::AUTHORIZATION) => (
            f.client_id.as_deref().unwrap_or(""),
            f.client_secret.as_deref().unwrap_or(""),
            if f.client_secret.is_some() {
                "client_secret_post"
            } else {
                "none"
            },
        ),
        _ => return problem("invalid_client"),
    };
    let (kind, key) = match f.grant_type.as_str() {
        "authorization_code" => ("code", f.code.as_deref()),
        "refresh_token" => ("refresh", f.refresh_token.as_deref()),
        _ => return problem("unsupported_grant_type"),
    };
    if f.resource.as_ref().is_some_and(|v| v != &a.resource()) {
        return problem("invalid_target");
    }
    let result = (|| -> rusqlite::Result<Response> {
        let mut c = a.db()?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let stored: Option<String> = tx
            .query_row(
                "SELECT secret FROM oauth_clients WHERE id=? AND method=?",
                params![id, method],
                |r| r.get(0),
            )
            .optional()?;
        if !stored.is_some_and(|s| {
            method == "none" || bool::from(s.as_bytes().ct_eq(digest(secret).as_bytes()))
        }) {
            return Ok(problem("invalid_client"));
        }
        let hash = a.key(key.unwrap_or(""));
        let raw:Option<String>=tx.query_row("SELECT data FROM oauth_grants WHERE key=? AND kind=? AND client=? AND expires>unixepoch()",params![hash,kind,id],|r|r.get(0)).optional()?;
        let Some(raw) = raw else {
            return Ok(problem("invalid_grant"));
        };
        if kind == "code" {
            let d: Value = serde_json::from_str(&raw).unwrap_or_default();
            let v = f.code_verifier.as_deref().unwrap_or("");
            if !(43..=128).contains(&v.len())
                || !v
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
                || d["challenge"] != digest(v)
                || d["redirect"].as_str() != f.redirect_uri.as_deref()
            {
                return Ok(problem("invalid_grant"));
            }
        }
        tx.execute(
            "DELETE FROM oauth_grants WHERE key=? OR expires<=unixepoch()",
            [hash],
        )?;
        tx.execute("UPDATE oauth_clients SET used=unixepoch() WHERE id=?", [id])?;
        let access = store(&tx, &a, "access", id, 3600, "")?;
        let refresh = store(&tx, &a, "refresh", id, 2592000, "")?;
        tx.commit()?;
        Ok(Json(json!({"access_token":access,"refresh_token":refresh,"token_type":"Bearer","expires_in":3600,"scope":"mcp"})).into_response())
    })();
    result.unwrap_or_else(db_error)
}
async fn connections(a: Inject<Auth>, headers: HeaderMap) -> Response {
    if a.session(&headers).is_none() {
        return Redirect::to("/login").into_response();
    }
    let result = (|| -> rusqlite::Result<Response> {
        let c = a.db()?;
        let mut stmt=c.prepare("SELECT id,name,redirects FROM oauth_clients WHERE EXISTS(SELECT 1 FROM oauth_grants WHERE client=id AND kind IN ('access','refresh','code') AND expires>unixepoch()) ORDER BY name,id")?;
        let mut rows = stmt.query([])?;
        let mut agents = String::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let urls: String = row.get(2)?;
            let callbacks: Vec<String> = serde_json::from_str(&urls).unwrap_or_default();
            agents.push_str(&format!("<section><strong>{}</strong><p>{}</p><form method=post><input name=id type=hidden value='{}'><button>Disconnect</button></form></section>",escape(&name),escape(&callbacks.join(", ")),escape(&id)));
        }
        if agents.is_empty() {
            agents.push_str("<p>No agents connected.</p>")
        }
        Ok(Html(format!("<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><title>Connected agents · MacroMCP</title><main style='max-width:36rem;margin:8vh auto;padding:1rem;font:18px system-ui;overflow-wrap:anywhere'><a href='/'>Food diary</a><h1>Connected agents</h1>{agents}</main>")).into_response())
    })();
    result.unwrap_or_else(db_error)
}
#[derive(Deserialize)]
struct Disconnect {
    id: String,
}
async fn disconnect(a: Inject<Auth>, headers: HeaderMap, Form(form): Form<Disconnect>) -> Response {
    if a.session(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) != Some(&a.origin) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match a
        .db()
        .and_then(|c| c.execute("DELETE FROM oauth_grants WHERE client=?", [form.id]))
    {
        Ok(_) => Redirect::to("/connections").into_response(),
        Err(e) => db_error(e),
    }
}
pub(super) fn routes(route: &mut laravel::routing::Router) {
    route
        .middleware(laravel::http::middleware::LimitBody::bytes(32768))
        .middleware(OAuthHeaders)
        .group(|route| {
            route.get("/.well-known/oauth-protected-resource/mcp", protected);
            route.get("/.well-known/oauth-protected-resource", protected);
            route.get("/.well-known/oauth-authorization-server", metadata);
            route.get("/connections", connections);
            route.post("/connections", disconnect);
            route.post("/oauth/register", register);
            route.get("/oauth/authorize", authorize);
            route.post("/oauth/consent", consent);
            route.post("/oauth/token", token);
        });
}

struct OAuthHeaders;
impl laravel::http::Middleware for OAuthHeaders {
    async fn handle(
        &self,
        req: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let mut r = next.run(req).await;
        r.headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        r.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            "frame-ancestors 'none'; base-uri 'none'".parse().unwrap(),
        );
        r.headers_mut()
            .insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
        Ok(r)
    }
}
