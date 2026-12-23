//! Password sign-in: Argon2id, random bearer cookies, a login rate limit and an origin
//! check.

use anyhow::{Result, bail};
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::http::{HeaderMap, header};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const COOKIE: &str = "zinfinite_session";
pub const SESSION_LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MIN_PASSWORD_CHARS: usize = 8;
const MAX_PASSWORD_BYTES: usize = 1024;
const MAX_SESSIONS: usize = 32;
const WINDOW: Duration = Duration::from_secs(60);
const MAX_FAILURES: u32 = 5;
const MAX_TRACKED: usize = 1024;

pub fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        bail!("the password must be at least {MIN_PASSWORD_CHARS} characters");
    }
    if password.len() > MAX_PASSWORD_BYTES {
        bail!("the password is too long");
    }
    Ok(())
}

pub fn hash_password(password: &str) -> Result<String> {
    check_password(password)?;
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow::anyhow!("salt: {e}"))?;
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("hashing the password: {e}"))?;
    Ok(hash.to_string())
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    password.len() <= MAX_PASSWORD_BYTES
        && PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Signed-in browsers and recent failures. Held in memory: stopping the program signs everyone out.
#[derive(Default)]
pub struct AuthStore {
    sessions: Mutex<HashMap<String, Instant>>,
    failures: Mutex<HashMap<String, (u32, Instant)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AuthStore {
    /// Sessions from an earlier run, with their ages in seconds.
    pub fn with(old: Vec<(String, u64)>) -> AuthStore {
        let made = |age: u64| Instant::now().checked_sub(Duration::from_secs(age));
        let sessions = old.into_iter().filter_map(|(t, age)| Some((t, made(age)?))).collect();
        AuthStore { sessions: Mutex::new(sessions), ..AuthStore::default() }
    }
    pub fn sessions(&self) -> Vec<(String, u64)> {
        lock(&self.sessions).iter().map(|(t, made)| (t.clone(), made.elapsed().as_secs())).collect()
    }

    pub fn create_session(&self) -> String {
        let mut s = lock(&self.sessions);
        s.retain(|_, made| made.elapsed() < SESSION_LIFETIME);
        if s.len() >= MAX_SESSIONS
            && let Some(oldest) = s.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone())
        {
            s.remove(&oldest);
        }
        let token = crate::random_hex(32);
        s.insert(token.clone(), Instant::now());
        token
    }

    /// True if any cookie header carries a live session.
    pub fn signed_in(&self, headers: &HeaderMap) -> bool {
        let s = lock(&self.sessions);
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, value)| name == COOKIE && s.get(value).is_some_and(|t| t.elapsed() < SESSION_LIFETIME))
    }

    /// Counts an attempt before it is checked, so parallel guesses cannot all slip in.
    /// False once an address has used up its tries for this minute.
    pub fn try_attempt(&self, who: &str) -> bool {
        let mut f = lock(&self.failures);
        if f.len() >= MAX_TRACKED {
            f.retain(|_, (_, since)| since.elapsed() < WINDOW);
        }
        let entry = f.entry(who.to_string()).or_insert((0, Instant::now()));
        if entry.1.elapsed() >= WINDOW {
            *entry = (0, Instant::now());
        }
        entry.0 += 1;
        entry.0 <= MAX_FAILURES
    }

    pub fn succeeded(&self, who: &str) {
        lock(&self.failures).remove(who);
    }
}

/// The address to rate limit: behind a local proxy, the one it says it saw.
pub fn client_ip(peer: SocketAddr, headers: &HeaderMap) -> String {
    peer.ip()
        .is_loopback()
        .then(|| headers.get("x-forwarded-for")?.to_str().ok()?.rsplit(',').next()?.trim().parse::<IpAddr>().ok())
        .flatten()
        .unwrap_or(peer.ip())
        .to_string()
}

/// Browsers send `Origin` on every POST and WebSocket; it must name this server, either
/// as the `Host` it was reached by or as the configured public origin.
pub fn origin_allowed(headers: &HeaderMap, public_origin: &str) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return false };
    let public = public_origin.trim_end_matches('/');
    if !public.is_empty() && origin.eq_ignore_ascii_case(public) {
        return true;
    }
    let authority = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://"));
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    matches!((authority, host), (Some(a), Some(h)) if a.eq_ignore_ascii_case(h))
}

pub fn session_cookie(token: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    let age = SESSION_LIFETIME.as_secs();
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{secure}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs.iter().map(|(k, v)| (header::HeaderName::from_static(k), HeaderValue::from_str(v).unwrap())).collect()
    }

    #[test]
    fn passwords() {
        assert!(hash_password("short").is_err());
        let h = hash_password("correct horse").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse", &h));
        assert!(!verify_password("wrong horse", &h));
        assert!(!verify_password("correct horse", "rubbish"));
    }

    #[test]
    fn origins_and_attempts() {
        let ok = headers(&[("origin", "http://127.0.0.1:7843"), ("host", "127.0.0.1:7843")]);
        assert!(origin_allowed(&ok, ""));
        let evil = headers(&[("origin", "http://evil.example"), ("host", "127.0.0.1:7843")]);
        assert!(!origin_allowed(&evil, ""));
        assert!(!origin_allowed(&headers(&[("host", "127.0.0.1:7843")]), ""));
        let proxied = headers(&[("origin", "https://attic.ts.net"), ("host", "127.0.0.1:7843")]);
        assert!(origin_allowed(&proxied, "https://attic.ts.net/"));

        let a = AuthStore::default();
        assert!((0..MAX_FAILURES).all(|_| a.try_attempt("x")));
        assert!(!a.try_attempt("x"));
        assert!(a.try_attempt("y"));
    }
}
