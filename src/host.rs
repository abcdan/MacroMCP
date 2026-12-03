mod dashboard;
mod oauth;
use super::*;
use axum::extract::Query;
use axum::{
    Form,
    extract::Request,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use laravel::{container::Inject, foundation::ApplicationBuilder};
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
    diary: MacroLog,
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
    auth: Inject<Auth>,
    axum::extract::Query(cont): axum::extract::Query<Continuation>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    Form(form): Form<Login>,
) -> Response {
    if !auth.matches(&form.secret) {
        let mut response = login_form(&uri.to_string(), true);
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        return response;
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
struct DashboardSession(Auth);

impl laravel::http::Middleware for DashboardSession {
    async fn handle(
        &self,
        req: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let valid = cookie(req.headers()).is_some_and(|t| {
            self.0
                .sessions
                .lock()
                .unwrap()
                .get(t)
                .is_some_and(|end| *end > Instant::now())
        });
        if !valid {
            return Ok(laravel::http::Response::from_http(
                Redirect::to("/login").into_response(),
            ));
        }
        let mut res = next.run(req).await;
        res.headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        Ok(res)
    }
}
type McpTransport = StreamableHttpService<MacroLog, LocalSessionManager>;

async fn handle_mcp(auth: Inject<Auth>, transport: Inject<McpTransport>, req: Request) -> Response {
    let valid = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|v| auth.matches(v) || auth.access(v));
    if valid {
        transport.handle(req).await.map(axum::body::Body::new)
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, format!("Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\", scope=\"mcp\"",auth.origin))],
        )
            .into_response()
    }
}
async fn logout(auth: Inject<Auth>, headers: HeaderMap) -> Response {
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
        .into_response()
}

fn page(name: &str, data: Value) -> Response {
    laravel::http::IntoResponse::into_response(laravel::view(name, data)).into_http()
}
fn login_form(action: &str, error: bool) -> Response {
    page("macro::login", json!({"action":action,"error":error}))
}
pub async fn serve(builder: ApplicationBuilder, app: MacroLog) -> Result<()> {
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
    let auth = Auth {
        origin,
        diary: app.clone(),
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
    let session = DashboardSession(auth.clone());
    let origin = auth.origin.clone();
    let web = builder
        .booted(|container| async move {
            let diary = container.resolve::<MacroLog>().await?;
            oauth::init(
                &diary
                    .conn()
                    .map_err(|e| laravel::Error::msg(e.to_string()))?,
            )
            .map_err(|e| laravel::Error::msg(e.to_string()))
        })
        .with_views(|views, _| {
            views.namespace("macro", laravel::embed!("src/views"));
        })
        .with_config(move |config, _| config.app.url = origin)
        .with_services(move |services| {
            services.instance(service);
            services.instance(auth);
        })
        .with_routing(move |routing, _| {
            routing.health("/health").routes(move |route| {
                route.get("/login", || async { login_form("/login", false) });
                route.post("/login", login);
                route.post("/logout", logout);
                route.middleware(session).group(diary_routes);
                oauth::routes(route);
                route.any("/mcp", handle_mcp);
            });
        })
        .try_create()?;
    web.serve(addr).await?;
    Ok(())
}

fn diary_routes(route: &mut laravel::routing::Router) {
    route.get("/", dashboard::show);
    route.get(
        "/api/entries",
        |app: Inject<MacroLog>, Query(p): Query<Period>| async move {
            app.list(p)
                .map(axum::Json)
                .map_err(|_| StatusCode::BAD_REQUEST)
        },
    );
    route.get(
        "/api/drinks",
        |app: Inject<MacroLog>, Query(p): Query<Period>| async move {
            app.drinks_in_period(p)
                .map(axum::Json)
                .map_err(|_| StatusCode::BAD_REQUEST)
        },
    );
    route.get(
        "/api/week",
        |app: Inject<MacroLog>, Query(p): Query<goals::Day>| async move {
            app.review(p)
                .map(axum::Json)
                .map_err(|_| StatusCode::BAD_REQUEST)
        },
    );
    route.get(
        "/api/plans",
        |app: Inject<MacroLog>, Query(p): Query<Period>| async move {
            app.plans(p)
                .map(axum::Json)
                .map_err(|_| StatusCode::BAD_REQUEST)
        },
    );
    route.get(
        "/api/progress",
        |app: Inject<MacroLog>, Query(p): Query<goals::Day>| async move {
            app.read_progress(p)
                .map(axum::Json)
                .map_err(|_| StatusCode::BAD_REQUEST)
        },
    );
}
