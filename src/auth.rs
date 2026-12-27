//! Signing in, and staying signed in.
//!
//! The app has no password form. It asks the platform for a *poll token*,
//! opens the platform's sign-in page for it in the user's browser, and waits
//! (a long poll) for the platform to say the user approved it there. That
//! gives a code, which is exchanged for an OAuth2 token.
//!
//! The token is kept where the OS keeps passwords (the keyring, Credential
//! Manager, the keychain). Where there is none the user stays signed in
//! until the app quits: nothing is written to a plain file.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use klbfw::{Client, Config, Token, json};
use serde_json::Value;
use stipple::platform::{SecureStoreError, secure_store};

use crate::api::{CLIENT_ID, Error, HOST, Result};

/// The secure store's key for the token.
const STORE_KEY: &str = "oauth2-token";

/// A sign-in the user has yet to approve in their browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    polltoken: String,
    /// The sign-in page, for the browser.
    pub url: String,
    /// A short address for the same page, to type on another device.
    pub short_url: Option<String>,
    /// When the platform stops waiting.
    expires: Instant,
}

fn client() -> Client {
    Client::with_config(Config::for_host(HOST))
}

/// Start a sign-in: ask the platform for a poll token.
pub fn begin() -> Result<Pending> {
    let r = client().do_request(
        &format!("OAuth2/App/{CLIENT_ID}:token_create"),
        "POST",
        json!({}),
    )?;
    let data = r.data.unwrap_or_default();
    let polltoken = data["polltoken"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| Error::new("The sign-in couldn't be started."))?
        .to_string();
    let lifetime = data["lifetime"].as_u64().unwrap_or(900);
    Ok(Pending {
        url: format!(
            "https://{HOST}/_rest/OAuth2:auth?response_type=code&client_id={CLIENT_ID}\
             &redirect_uri=polltoken%3A{polltoken}&scope=profile"
        ),
        short_url: data["xox"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        polltoken,
        expires: Instant::now() + Duration::from_secs(lifetime),
    })
}

/// Wait for the user to approve `pending` in their browser. `None` when
/// `cancel` was set, or the platform stopped waiting, first.
pub fn wait(pending: &Pending, cancel: &AtomicBool) -> Result<Option<Token>> {
    let poll = format!("OAuth2/App/{CLIENT_ID}:token_poll");
    let mut failures = 0;
    while Instant::now() < pending.expires && !cancel.load(Ordering::Relaxed) {
        // The platform holds the request for about ten seconds when there is
        // nothing to say yet, so this doesn't spin.
        let asked = Instant::now();
        let r = match client().do_request(&poll, "POST", json!({ "polltoken": pending.polltoken }))
        {
            Ok(r) => r,
            // A dropped connection while waiting isn't the end of it.
            Err(_) if failures < 5 => {
                failures += 1;
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        failures = 0;
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let data = r.data.unwrap_or_default();
        if let Some(code) = data["response"]["code"].as_str() {
            return exchange(code).map(Some);
        }
        // An answer that came at once says to ask again; don't hammer.
        if asked.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    Ok(None)
}

/// Trade the code the platform gave for a token.
fn exchange(code: &str) -> Result<Token> {
    token_request(json!({
        "client_id": CLIENT_ID,
        "grant_type": "authorization_code",
        "code": code,
        "noraw": true,
    }))
}

/// A new access token for a refresh token.
fn refresh(refresh_token: &str) -> Result<Token> {
    let mut token = token_request(json!({
        "client_id": CLIENT_ID,
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
        "noraw": true,
    }))?;
    // The platform may keep the refresh token as it is, and then leaves it
    // out of the answer.
    if token.refresh_token.is_empty() {
        token.refresh_token = refresh_token.to_string();
    }
    Ok(token)
}

/// Ask the token endpoint, as a form: the way OAuth2 has it, and the way
/// the platform's other clients do. Its answer is the token itself, or,
/// where `noraw` is heard, the platform's usual envelope around it (as its
/// errors always are), so both are read.
fn token_request(params: Value) -> Result<Token> {
    let form: Vec<String> = params
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| {
            let value = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            format!("{key}={}", percent(&value))
        })
        .collect();
    let unreachable = |e: &dyn std::fmt::Display| Error::new(format!("Couldn't reach {HOST}: {e}"));
    let response = rsurl::Request::new("POST", &format!("https://{HOST}/_rest/OAuth2:token"))
        .map_err(|e| unreachable(&e))?
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form.join("&"))
        .connect_timeout(std::time::Duration::from_secs(10))
        .max_time(std::time::Duration::from_secs(30))
        .send()
        .map_err(|e| unreachable(&e))?;
    let answer: Value = serde_json::from_slice(&response.body)
        .map_err(|_| Error::new("The platform's answer to the sign-in couldn't be read."))?;
    token_answer(&answer)
}

/// The token in the token endpoint's answer, or why there is none.
fn token_answer(answer: &Value) -> Result<Token> {
    if answer["result"].as_str() == Some("error") || answer["error"].is_string() {
        let why = ["error_description", "error"]
            .iter()
            .find_map(|key| answer[*key].as_str())
            .unwrap_or("The platform refused the sign-in.");
        return Err(Error::new(why));
    }
    let token = match answer.get("data") {
        Some(data) if answer.get("result").is_some() => data,
        _ => answer,
    };
    token_from(token).ok_or_else(|| Error::new("The platform returned no access token."))
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// A token out of the platform's (or the store's) JSON.
fn token_from(v: &Value) -> Option<Token> {
    let field = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    let token = Token::new(
        field("access_token"),
        field("refresh_token"),
        CLIENT_ID.to_string(),
        v["expires_in"].as_i64().unwrap_or(0) as i32,
    );
    (!token.access_token.is_empty() || !token.refresh_token.is_empty()).then_some(token)
}

fn token_json(token: &Token, with_access: bool) -> Vec<u8> {
    let access = if with_access {
        token.access_token.as_str()
    } else {
        ""
    };
    json!({
        "access_token": access,
        "refresh_token": token.refresh_token,
        "expires_in": token.expires_in,
    })
    .to_string()
    .into_bytes()
}

/// Whether the token outlives the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// In the OS's secure store.
    Stored,
    /// There is no secure store to keep it in: signed in until the app
    /// quits.
    SessionOnly,
}

/// Keep `token` for the next run.
pub fn save(token: &Token) -> Kept {
    // A test's sign-in is nobody's: it never reaches the store.
    if cfg!(test) {
        return Kept::SessionOnly;
    }
    let store = secure_store();
    let saved = match store.set(STORE_KEY, &token_json(token, true)) {
        // The refresh token alone gets a new access token on the next run.
        Err(SecureStoreError::TooLarge) if token.has_refresh_token() => {
            store.set(STORE_KEY, &token_json(token, false))
        }
        other => other,
    };
    match saved {
        Ok(()) => Kept::Stored,
        Err(e) => {
            eprintln!("ffst-desktop: the sign-in can't be kept for the next run: {e}");
            Kept::SessionOnly
        }
    }
}

/// The token kept by an earlier run, ready to use; `None` when there is none
/// or it no longer works. This blocks: on the keyring, which may ask for its
/// password, and on the platform when the access token wasn't kept.
pub fn restore() -> Option<Token> {
    if cfg!(test) {
        return None;
    }
    let bytes = match secure_store().get(STORE_KEY) {
        Ok(bytes) => bytes?,
        Err(e) => {
            eprintln!("ffst-desktop: the saved sign-in can't be read: {e}");
            return None;
        }
    };
    let token = token_from(&serde_json::from_slice(&bytes).ok()?)?;
    if !token.access_token.is_empty() {
        return Some(token);
    }
    match refresh(&token.refresh_token) {
        Ok(token) => {
            save(&token);
            Some(token)
        }
        Err(e) => {
            eprintln!("ffst-desktop: the saved sign-in no longer works: {e}");
            None
        }
    }
}

/// Forget the kept token (signing out).
pub fn forget() {
    // Nor does a test's sign-out remove the sign-in kept by the app the
    // user runs.
    if cfg!(test) {
        return;
    }
    if let Err(e) = secure_store().remove(STORE_KEY) {
        eprintln!("ffst-desktop: the saved sign-in couldn't be removed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_round_trips_through_the_store_format() {
        let token = Token::new("access".into(), "refresh".into(), CLIENT_ID.into(), 3600);
        let back = token_from(&serde_json::from_slice(&token_json(&token, true)).unwrap()).unwrap();
        assert_eq!(back.access_token, "access");
        assert_eq!(back.refresh_token, "refresh");
        assert_eq!(back.client_id, CLIENT_ID);
        assert_eq!(back.expires_in, 3600);

        let slim =
            token_from(&serde_json::from_slice(&token_json(&token, false)).unwrap()).unwrap();
        assert_eq!(slim.access_token, "");
        assert_eq!(slim.refresh_token, "refresh");
    }

    #[test]
    fn the_token_endpoint_answers_bare_or_in_the_envelope() {
        let token = json!({"access_token": "a", "refresh_token": "r", "expires_in": 3600, "token_type": "bearer"});
        for answer in [token.clone(), json!({"result": "success", "data": token})] {
            let read = token_answer(&answer).unwrap();
            assert_eq!(
                (read.access_token.as_str(), read.refresh_token.as_str()),
                ("a", "r")
            );
        }
        let refused = json!({"result": "error", "error": "Invalid code", "token": "unknown_error"});
        assert_eq!(token_answer(&refused).unwrap_err().message, "Invalid code");
        let oauth = json!({"error": "invalid_grant", "error_description": "Code expired"});
        assert_eq!(token_answer(&oauth).unwrap_err().message, "Code expired");
        assert_eq!(percent("a b&c=é"), "a%20b%26c%3D%C3%A9");
    }

    #[test]
    fn an_answer_without_tokens_is_no_token() {
        assert!(token_from(&json!({})).is_none());
        assert!(token_from(&json!({"access_token": ""})).is_none());
        assert!(token_from(&Value::Null).is_none());
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// The platform starts a sign-in for this app and waits for it. Nothing
    /// is approved: the wait is cancelled before it starts.
    #[test]
    #[ignore = "talks to ff.st"]
    fn live_a_sign_in_starts_and_can_be_cancelled() {
        let pending = begin().expect("a poll token");
        assert!(pending.url.starts_with("https://ff.st/_rest/OAuth2:auth?"));
        // The token endpoint is reached and its refusal read.
        assert_eq!(exchange("bogus").unwrap_err().message, "Invalid code");
        assert!(pending.url.contains(CLIENT_ID));
        assert!(pending.expires > Instant::now() + Duration::from_secs(60));
        let cancel = AtomicBool::new(true);
        assert!(wait(&pending, &cancel).expect("no error").is_none());
    }
}
