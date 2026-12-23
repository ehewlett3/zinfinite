//! The browser interface: the same terminal bytes in xterm.js, with a picture beside it.

pub mod auth;
mod socket;

use crate::owner::hub::HubHandle;
use crate::owner::reboot::{self, SignedIn};
use crate::screen::model::Picture;
use anyhow::{Context, Result, bail};
use auth::AuthStore;
use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Form, Path, Request, State, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use tokio::sync::{Semaphore, watch};
use zi_engine::config::Config;

/// The only picture a browser may fetch: whatever the engine named last.
pub type PictureSlot = Arc<RwLock<Option<Picture>>>;

const MAX_PICTURE_BYTES: u64 = 20 * 1024 * 1024;
/// xterm.js needs inline styles; nothing else is loosened.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

macro_rules! asset {
    ($name:literal, $kind:literal) => {
        get(|| async { ([(header::CONTENT_TYPE, $kind)], include_str!(concat!("assets/", $name))) })
    };
}

struct App {
    auth: Arc<AuthStore>,
    password_hash: String,
    public_origin: String,
    /// Argon2 is deliberately expensive; only this many run at once.
    hashing: Semaphore,
    hub: HubHandle,
    pictures: PictureSlot,
}

pub struct Server {
    pub addr: SocketAddr,
    /// Addresses for other machines, if they may connect.
    pub others: Vec<String>,
    stop: watch::Sender<bool>,
    auth: Arc<AuthStore>,
    password_hash: String,
}

impl Server {
    /// Who is signed in, for the next run of the program.
    pub fn signed_in(&self) -> SignedIn {
        SignedIn { password_hash: self.password_hash.clone(), sessions: self.auth.sessions() }
    }
    pub fn stop(self) {
        let _ = self.stop.send(true);
    }
}

pub fn check_password_set(cfg: &Config) -> Result<()> {
    if cfg.web.password_hash.is_empty() {
        bail!("set a web password first: zinfinite web set-password");
    }
    Ok(())
}

/// Binds and serves in the background. Reads the config afresh, so a password set since
/// the owner started is honoured.
pub async fn start(config_file: &std::path::Path, hub: HubHandle, pictures: PictureSlot) -> Result<Server> {
    let cfg = Config::load_from(config_file)?;
    check_password_set(&cfg)?;
    let who = match cfg.web.network.as_str() {
        "" => Who::Bind,
        "lan" => Who::Lan,
        "lan+tailscale" => Who::LanAndTailnet,
        other => {
            bail!("network under [web] in the config is \"{other}\"; it can be \"\", \"lan\" or \"lan+tailscale\"")
        }
    };
    let bind = match (&who, cfg.web.bind.rsplit_once(':')) {
        (Who::Bind, _) | (_, None) => cfg.web.bind.clone(),
        // IPv4 only: a home network's IPv6 addresses are usually open to the whole internet.
        (_, Some((_, port))) => format!("0.0.0.0:{port}"),
    };
    let mut tries = 0;
    let listener = loop {
        match tokio::net::TcpListener::bind(&bind).await {
            // The last server may still be letting go of it.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 20 => tries += 1,
            r => break r.with_context(|| format!("listening on {bind}"))?,
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    let others = zi_engine::setup::addresses(&cfg);
    let addr = listener.local_addr()?;
    let password_hash = cfg.web.password_hash;
    let auth = Arc::new(AuthStore::with(reboot::take_signed_in(&password_hash)));
    let app = Arc::new(App {
        auth: auth.clone(),
        password_hash: password_hash.clone(),
        public_origin: cfg.web.public_origin,
        hashing: Semaphore::new(2),
        hub,
        pictures,
    });
    let router = Router::new()
        .route("/", get(index))
        .route("/login", post(login))
        .route("/ping", get(ping))
        .route("/ws", get(upgrade))
        .route("/picture/{id}", get(picture))
        .route("/app.js", asset!("app.js", "text/javascript; charset=utf-8"))
        .route("/app.css", asset!("app.css", "text/css; charset=utf-8"))
        .route("/xterm.js", asset!("xterm.js", "text/javascript; charset=utf-8"))
        .route("/addon-fit.js", asset!("addon-fit.js", "text/javascript; charset=utf-8"))
        .route("/xterm.css", asset!("xterm.css", "text/css; charset=utf-8"))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .layer(axum::middleware::map_response(harden))
        .layer(axum::middleware::from_fn(move |peer, request, next| gate(who, peer, request, next)))
        .with_state(app);
    let (stop, mut stopped) = watch::channel(false);
    tokio::spawn(async move {
        let serve = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
            .with_graceful_shutdown(async move {
                let _ = stopped.wait_for(|s| *s).await;
            });
        if let Err(e) = serve.await {
            eprintln!("zinfinite: web server: {e}");
        }
    });
    Ok(Server { addr, others, stop, auth, password_hash })
}

/// Who may connect at all, password or no.
#[derive(Clone, Copy)]
enum Who {
    /// Whoever can reach the configured address.
    Bind,
    Lan,
    LanAndTailnet,
}
impl Who {
    fn admits(self, peer: SocketAddr, headers: &HeaderMap) -> bool {
        // Behind a proxy on this machine, what counts is who is at the other end of it.
        let Ok(ip) = auth::client_ip(peer, headers).parse::<IpAddr>() else { return false };
        // `tailscale serve` is such a proxy, and was set up on purpose.
        let tailnet = matches!(self, Who::LanAndTailnet) || peer.ip().is_loopback();
        match (self, ip) {
            (Who::Bind, _) => true,
            (_, ip) if ip.is_loopback() => true,
            (_, IpAddr::V4(a)) if a.is_private() || a.is_link_local() => true,
            _ => tailnet && zi_engine::setup::tailnet(&ip),
        }
    }
}
async fn gate(who: Who, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request, next: Next) -> Response {
    if who.admits(peer, request.headers()) { next.run(request).await } else { StatusCode::FORBIDDEN.into_response() }
}

async fn harden(mut r: Response) -> Response {
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // Not "no-referrer": that makes the sign-in form post `Origin: null`.
        (header::REFERRER_POLICY, "same-origin"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        r.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    r
}

fn login_page(status: StatusCode, message: &str) -> Response {
    let page = include_str!("assets/login.html").replace("{message}", message);
    (status, Html(page)).into_response()
}

async fn index(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if app.auth.signed_in(&headers) {
        let page = include_str!("assets/index.html");
        // The program can only start itself afresh where the system lets it.
        let page = if cfg!(unix) { page.into() } else { page.replace("value=\"reboot\"", "value=\"reboot\" hidden") };
        Html(page).into_response()
    } else {
        login_page(StatusCode::OK, "")
    }
}

/// Lets the page tell a dropped connection from an ended session, and one run of the program from the next.
async fn ping(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if app.auth.signed_in(&headers) {
        reboot::boot_id().into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

#[derive(serde::Deserialize)]
struct Login {
    password: String,
}

async fn login(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<Login>,
) -> Response {
    if !auth::origin_allowed(&headers, &app.public_origin) {
        return (StatusCode::FORBIDDEN, "Cross-origin sign-in refused.").into_response();
    }
    let who = auth::client_ip(peer, &headers);
    if !app.auth.try_attempt(&who) {
        return login_page(StatusCode::TOO_MANY_REQUESTS, "Too many attempts. Wait a minute.");
    }
    let Ok(permit) = app.hashing.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let hash = app.password_hash.clone();
    let right = tokio::task::spawn_blocking(move || auth::verify_password(&form.password, &hash)).await;
    drop(permit);
    if !right.unwrap_or(false) {
        return login_page(StatusCode::UNAUTHORIZED, "That is not the password.");
    }
    app.auth.succeeded(&who);
    let secure = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()).is_some_and(|o| o.starts_with("https:"));
    let cookie = auth::session_cookie(&app.auth.create_session(), secure);
    ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
}

async fn upgrade(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !auth::origin_allowed(&headers, &app.public_origin) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !app.auth.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let hub = app.hub.clone();
    ws.max_message_size(64 * 1024).on_upgrade(move |socket| socket::serve(socket, hub))
}

/// The image type by content, so that nothing but a picture can ever be served.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

async fn picture(State(app): State<Arc<App>>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !app.auth.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // The request only ever selects "the current one"; no path comes from the browser.
    let current = app.pictures.read().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(picture) = current.filter(|p| p.id == id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let small = tokio::fs::metadata(&picture.path).await.is_ok_and(|m| m.is_file() && m.len() <= MAX_PICTURE_BYTES);
    if !small {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::fs::read(&picture.path).await {
        Ok(bytes) => match image_type(&bytes) {
            Some(kind) => ([(header::CONTENT_TYPE, kind)], bytes).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_internet_is_refused() {
        let admits = |who: Who, peer: &str, via: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(v) = via {
                h.insert("x-forwarded-for", v.parse().unwrap());
            }
            who.admits(SocketAddr::new(peer.parse().unwrap(), 5), &h)
        };
        for who in [Who::Lan, Who::LanAndTailnet] {
            assert!(admits(who, "192.168.1.20", None) && admits(who, "127.0.0.1", None));
            assert!(admits(who, "127.0.0.1", Some("100.98.1.2")), "tailscale serve");
            assert!(!admits(who, "8.8.8.8", None) && !admits(who, "127.0.0.1", Some("8.8.8.8")));
            assert!(!admits(who, "8.8.8.8", Some("192.168.1.20")), "a header proves nothing from outside");
        }
        assert!(!admits(Who::Lan, "100.98.1.2", None));
        assert!(admits(Who::LanAndTailnet, "100.98.1.2", None));
    }
}
