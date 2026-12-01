mod oauth;
use super::*;
use axum::{
    Form, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use rand::{RngCore, rngs::OsRng};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};
use subtle::ConstantTimeEq;

#[derive(Clone)]
struct Auth {
    secret_hash: [u8; 32],
    sessions: Arc<Mutex<HashMap<String, Instant>>>,
    secure: bool,
    origin: String,
    path: PathBuf,
}
impl Auth {
    fn matches(&self, candidate: &str) -> bool {
        self.secret_hash
            .ct_eq(&Sha256::digest(candidate.as_bytes()))
            .into()
    }
}
#[derive(Deserialize)]
struct Login {
    secret: String,
}

#[derive(Deserialize)]
struct Continuation {
    resume: Option<String>,
}
async fn login(
    State(auth): State<Auth>,
    axum::extract::Query(cont): axum::extract::Query<Continuation>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    Form(form): Form<Login>,
) -> Response {
    if !auth.matches(&form.secret) {
        return (
            StatusCode::UNAUTHORIZED,
            Html(
                include_str!("login.html")
                    .replace(
                        "action=\"/login\"",
                        &format!("action=\"{}\"", oauth::escape(&uri.to_string())),
                    )
                    .replace("<!--error-->", "<p>Incorrect secret. Try again.</p>"),
            ),
        )
            .into_response();
    }
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    let token = hex::encode(bytes);
    let mut sessions = auth.sessions.lock().unwrap();
    sessions.retain(|_, expiry| *expiry > Instant::now());
    sessions.insert(token.clone(), Instant::now() + Duration::from_secs(43200));
    let secure = if auth.secure { "; Secure" } else { "" };
    (
        [(
            header::SET_COOKIE,
            format!("macro_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=43200{secure}"),
        )],
        Redirect::to(
            cont.resume
                .as_deref()
                .filter(|s| {
                    s.starts_with("/oauth/authorize?")
                        && s.is_ascii()
                        && !s.bytes().any(|b| b.is_ascii_control())
                })
                .unwrap_or("/"),
        ),
    )
        .into_response()
}
fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|s| s.trim().strip_prefix("macro_session="))
}
async fn dashboard_auth(State(auth): State<Auth>, req: Request, next: Next) -> Response {
    let valid = cookie(req.headers()).is_some_and(|t| {
        auth.sessions
            .lock()
            .unwrap()
            .get(t)
            .is_some_and(|end| *end > Instant::now())
    });
    if !valid {
        return Redirect::to("/login").into_response();
    }
    let mut res = next.run(req).await;
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    res
}
async fn bearer(State(auth): State<Auth>, req: Request, next: Next) -> Response {
    let valid = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|v| auth.matches(v) || auth.access(v));
    if valid {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, format!("Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\", scope=\"mcp\"",auth.origin))],
        )
            .into_response()
    }
}
async fn logout(State(auth): State<Auth>, headers: HeaderMap) -> impl IntoResponse {
    if let Some(t) = cookie(&headers) {
        auth.sessions.lock().unwrap().remove(t);
    }
    (
        [(
            header::SET_COOKIE,
            "macro_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0",
        )],
        Redirect::to("/login"),
    )
}

pub async fn serve(app: MacroLog) -> Result<()> {
    let secret = std::env::var("MACROMCP_SECRET")?;
    ensure!(
        secret.trim() == secret && secret.len() >= 32,
        "Set MACROMCP_SECRET to at least 32 characters"
    );
    let domain = std::env::var("MACROMCP_DOMAIN")
        .ok()
        .filter(|v| !v.is_empty());
    let addr = std::env::var("MACROMCP_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let origin = match domain.as_ref() {
        Some(host) => format!("https://{host}"),
        None => std::env::var("MACROMCP_ORIGIN").unwrap_or_else(|_| format!("http://{addr}")),
    };
    let parsed = url::Url::parse(&origin)?;
    ensure!(
        parsed.origin().ascii_serialization() == origin
            && (parsed.scheme() == "https"
                || matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
        "Set a canonical HTTPS origin or HTTP loopback origin"
    );
    oauth::init(&app.conn()?)?;
    let auth = Auth {
        origin,
        path: app.db.clone(),
        secret_hash: Sha256::digest(secret.as_bytes()).into(),
        sessions: Default::default(),
        secure: domain.is_some(),
    };
    let mut config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .enforce_origin_validation();
    if let Some(host) = domain {
        config = config
            .with_allowed_hosts([host.clone()])
            .with_allowed_origins([format!("https://{host}")]);
    }
    let mcp_app = app.clone();
    let service: StreamableHttpService<MacroLog, LocalSessionManager> =
        StreamableHttpService::new(move || Ok(mcp_app.clone()), Default::default(), config);
    let mcp = Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn_with_state(auth.clone(), bearer));
    let private = Router::new()
        .route(
            "/",
            get(|State(app): State<MacroLog>| async move {
                Html(
                    include_str!("dashboard.html").replace(
                        "DIARY_TODAY",
                        &chrono::Utc::now()
                            .with_timezone(&app.timezone)
                            .date_naive()
                            .to_string(),
                    ),
                )
            }),
        )
        .route(
            "/api/entries",
            get(
                |State(app): State<MacroLog>,
                 axum::extract::Query(p): axum::extract::Query<Period>| async move {
                    app.list(p)
                        .map(axum::Json)
                        .map_err(|_| StatusCode::BAD_REQUEST)
                },
            ),
        )
        .route(
            "/api/drinks",
            get(
                |State(app): State<MacroLog>,
                 axum::extract::Query(p): axum::extract::Query<Period>| async move {
                    app.drinks_in_period(p)
                        .map(axum::Json)
                        .map_err(|_| StatusCode::BAD_REQUEST)
                },
            ),
        )
        .route(
            "/api/week",
            get(
                |State(app): State<MacroLog>,
                 axum::extract::Query(p): axum::extract::Query<goals::Day>| async move {
                    app.review(p)
                        .map(axum::Json)
                        .map_err(|_| StatusCode::BAD_REQUEST)
                },
            ),
        )
        .route(
            "/api/plans",
            get(
                |State(app): State<MacroLog>,
                 axum::extract::Query(p): axum::extract::Query<Period>| async move {
                    app.plans(p)
                        .map(axum::Json)
                        .map_err(|_| StatusCode::BAD_REQUEST)
                },
            ),
        )
        .route(
            "/api/progress",
            get(
                |State(app): State<MacroLog>,
                 axum::extract::Query(day): axum::extract::Query<goals::Day>| async move {
                    app.read_progress(day)
                        .map(axum::Json)
                        .map_err(|_| StatusCode::BAD_REQUEST)
                },
            ),
        )
        .with_state(app)
        .layer(middleware::from_fn_with_state(auth.clone(), dashboard_auth));
    let router = Router::new()
        .route(
            "/login",
            get(|| async { Html(include_str!("login.html")) }).post(login),
        )
        .merge(oauth::routes())
        .route("/logout", post(logout))
        .with_state(auth)
        .merge(private)
        .merge(mcp)
        .route("/health", get(|| async { "ok" }));

    axum::serve(tokio::net::TcpListener::bind(addr).await?, router).await?;
    Ok(())
}
