use axum::http::HeaderMap;
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const COOKIE_NAME: &str = "midori_session";

pub fn sign_session(secret: &[u8]) -> String {
    let payload = "midori-authed-v1";
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC key");
    mac.update(payload.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    format!("{payload}.{sig}")
}

pub fn verify_token(token: &str, secret: &[u8]) -> bool {
    let Some((payload, sig_hex)) = token.split_once('.') else {
        return false;
    };
    let Ok(sig_bytes) = hex::decode(sig_hex) else {
        return false;
    };
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC key");
    mac.update(payload.as_bytes());
    mac.verify_slice(&sig_bytes).is_ok()
}

pub fn extract_cookie(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(axum::http::header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix(&format!("{COOKIE_NAME}=")) {
            return Some(val.to_string());
        }
    }
    None
}

pub fn is_authorized(headers: &HeaderMap, secret: &[u8]) -> bool {
    extract_cookie(headers)
        .map(|tok| verify_token(&tok, secret))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sign_and_verify() {
        let secret = b"test-secret-key";
        let token = sign_session(secret);
        assert!(verify_token(&token, secret));
        assert!(!verify_token(&token, b"wrong-secret"));
        assert!(!verify_token("tampered.1234", secret));
    }
}
