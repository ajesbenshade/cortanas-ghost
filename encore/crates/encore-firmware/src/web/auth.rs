use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use ring::rand::SecureRandom;
use serde_json::json;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use subtle::ConstantTimeEq;
use tracing::warn;

pub const ADMIN_TOKEN_PATH: &str = "/lsync/encore/admin.token";
const ADMIN_TOKEN_KEY_LEN: usize = 32;
const ADMIN_HEADER_PREFIX: &str = "Bearer ";

fn generate_admin_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; ADMIN_TOKEN_KEY_LEN];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow::anyhow!("secure random source failed"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

fn persist_admin_token(token: &str, path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

pub fn issue_setup_token() -> anyhow::Result<String> {
    let token = generate_admin_token()?;
    persist_admin_token(&token, Path::new(ADMIN_TOKEN_PATH))?;
    Ok(token)
}

pub fn ensure_admin_token() -> anyhow::Result<String> {
    match std::fs::read_to_string(ADMIN_TOKEN_PATH) {
        Ok(token) => {
            let token = token.trim();
            if token.is_empty() {
                anyhow::bail!("administrator token file is empty");
            }
            Ok(token.to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => issue_setup_token(),
        Err(e) => Err(e.into()),
    }
}

pub fn remove_admin_token() {
    if let Err(e) = std::fs::remove_file(ADMIN_TOKEN_PATH) {
        if e.kind() != std::io::ErrorKind::NotFound {
            warn!("Web: failed to remove administrator token: {}", e);
        }
    }
}

fn token_matches(header_value: Option<&str>, expected: &[u8]) -> bool {
    let Some(candidate) = header_value
        .and_then(|value| value.strip_prefix(ADMIN_HEADER_PREFIX))
        .map(str::as_bytes)
    else {
        return false;
    };
    !expected.is_empty() && candidate.ct_eq(expected).unwrap_u8() == 1
}

pub fn supplied_token_is_valid(candidate: &str) -> bool {
    std::fs::read_to_string(ADMIN_TOKEN_PATH)
        .ok()
        .is_some_and(|expected| {
            !expected.trim().is_empty()
                && candidate
                    .as_bytes()
                    .ct_eq(expected.trim().as_bytes())
                    .unwrap_u8()
                    == 1
        })
}

pub fn admin_token_is_provisioned() -> bool {
    Path::new(ADMIN_TOKEN_PATH).exists()
}

fn requires_admin(method: &Method, path: &str) -> bool {
    (method == Method::POST
        && matches!(
            path,
            "/api/config"
                | "/api/reboot"
                | "/api/factory-reset"
                | "/api/update"
                | "/api/firmware/flash"
        ))
        || (method != Method::GET && path.starts_with("/api/debug/"))
}

fn error(status: StatusCode, message: &'static str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

pub async fn require_admin(req: Request, next: Next) -> Response {
    if matches!(req.uri().path(), "/api/setup/complete" | "/api/admin/token")
        && !req
            .extensions()
            .get::<axum::extract::ConnectInfo<super::Link>>()
            .is_some_and(|link| link.0.usb)
    {
        return error(StatusCode::FORBIDDEN, "connect by USB over HTTPS to pair");
    }
    if !requires_admin(req.method(), req.uri().path()) {
        return next.run(req).await;
    }

    let configured = match std::fs::read_to_string(ADMIN_TOKEN_PATH) {
        Ok(token) => token,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "administrator credential is not provisioned",
            );
        }
        Err(e) => {
            warn!("Web: cannot read administrator token: {}", e);
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "administrator credential is unavailable",
            );
        }
    };
    let configured = configured.trim().as_bytes();
    let supplied = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if !token_matches(supplied, configured) {
        return error(
            StatusCode::UNAUTHORIZED,
            "valid administrator credential required",
        );
    }

    next.run(req).await
}

pub async fn reject_cleartext_management(req: Request, next: Next) -> Response {
    if requires_admin(req.method(), req.uri().path())
        || matches!(
            req.uri().path(),
            "/api/setup/complete" | "/api/admin/token" | "/ws"
        )
    {
        return error(
            StatusCode::UPGRADE_REQUIRED,
            "management requests require HTTPS",
        );
    }
    next.run(req).await
}

pub async fn admin_token_handler() -> Response {
    if !admin_token_is_provisioned() {
        return error(StatusCode::CONFLICT, "complete setup first");
    }
    match ensure_admin_token() {
        Ok(token) => Json(json!({ "admin_token": token })).into_response(),
        Err(e) => {
            warn!("Web: cannot provision administrator token: {}", e);
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "administrator credential is unavailable",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{requires_admin, token_matches};
    use axum::http::Method;

    #[test]
    fn privileged_post_paths_require_administrator_authorization() {
        assert!(requires_admin(&Method::POST, "/api/update"));
        assert!(requires_admin(&Method::POST, "/api/firmware/flash"));
        assert!(requires_admin(&Method::POST, "/api/debug/uart/send"));
        assert!(requires_admin(&Method::POST, "/api/reboot"));
        assert!(requires_admin(&Method::POST, "/api/factory-reset"));
        assert!(requires_admin(&Method::POST, "/api/config"));
        assert!(!requires_admin(&Method::GET, "/api/config"));
        assert!(!requires_admin(&Method::POST, "/api/setup/complete"));
    }

    #[test]
    fn bearer_token_rejects_missing_invalid_and_wrong_scheme_values() {
        let expected = b"01234567890123456789012345678901";
        assert!(token_matches(
            Some("Bearer 01234567890123456789012345678901"),
            expected
        ));
        assert!(!token_matches(None, expected));
        assert!(!token_matches(
            Some("Basic 01234567890123456789012345678901"),
            expected
        ));
        assert!(!token_matches(Some("Bearer wrong"), expected));
    }
}
