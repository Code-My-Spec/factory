//! The plant's own sign-in to the server that keeps its order book, by the
//! OAuth device grant, and the credential it keeps for it.
//!
//! `harness sign-in <url>` registers a client once, prints where to approve
//! and the code to enter, and waits for the approval. `token` gives an access
//! token to dial with, refreshing one about to expire. The credential is one
//! file a server, `plant_oauth_<host>.json` in the state directory, readable
//! only by its owner. No token or secret is ever printed.

use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The server's base URL, http or https with no path, from any URL of it (a socket's too).
pub fn base(url: &str) -> Result<String, String> {
    let (scheme, rest) = url.split_once("://").ok_or(format!("{url} is not a URL"))?;
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    match (scheme, host) {
        (_, "") => Err(format!("{url} names no host")),
        ("wss" | "https", host) => Ok(format!("https://{host}")),
        (_, host) => Ok(format!("http://{host}")),
    }
}

fn path(state_dir: &str, base: &str) -> PathBuf {
    let host: String = base.split("://").last().unwrap_or_default().chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
    PathBuf::from(state_dir).join(format!("plant_oauth_{host}.json"))
}

fn read(state_dir: &str, base: &str) -> Value {
    // Only an object is a credential: anything else is no credential, not one to write fields into.
    std::fs::read_to_string(path(state_dir, base)).ok().and_then(|body| serde_json::from_str(&body).ok()).filter(Value::is_object).unwrap_or(json!({}))
}

// Written whole, for its owner only, and moved into place, so no reader sees half a file.
fn save(state_dir: &str, base: &str, credential: &Value) -> Result<(), String> {
    use std::io::Write;
    let file = path(state_dir, base);
    let tmp = file.with_extension("tmp");
    let fail = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(state_dir).map_err(fail)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&tmp).and_then(|mut f| f.write_all(credential.to_string().as_bytes())).map_err(fail)?;
    std::fs::rename(&tmp, &file).map_err(fail)
}

// A 2xx body, or the server's error code alone: a body may hold a token, so none is carried into a message.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
#[expect(clippy::map_err_ignore, reason = "a parse error may quote the body, which may hold a token")]
fn request(url: &str, form: Option<&[(&str, &str)]>, body: Option<&Value>) -> Result<Value, String> {
    let request = ureq::post(url).timeout(Duration::from_secs(30));
    let sent = match (form, body) {
        (Some(form), _) => request.send_form(form),
        (_, body) => request.send_json(body.unwrap_or(&json!({}))),
    };
    match sent {
        Ok(response) => response.into_json().map_err(|_| "the server's answer was not understood".into()),
        Err(ureq::Error::Status(_, response)) => {
            let said: Value = response.into_json().unwrap_or_default();
            Err(said["error"].as_str().unwrap_or("no error given").to_string())
        }
        Err(why) => Err(format!("{url} unreachable: {why}")),
    }
}

// The server takes only a UUID as a device id. Made once, and kept with the credential.
fn device_id() -> String {
    let mut bytes = [0u8; 16];
    let random = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes));
    if random.is_err() {
        // shortcut: no /dev/urandom (Windows) falls back to the clock and the process id; it only has to differ between machines.
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        bytes = (nanos ^ (u128::from(std::process::id()) << 64)).to_le_bytes();
    }
    // The bytes in order, as hex: 8-4-4-4-12 digits.
    let n = u128::from_be_bytes(bytes);
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", n >> 96, (n >> 80) & 0xffff, (n >> 64) & 0xffff, (n >> 48) & 0xffff, n & 0xffff_ffff_ffff)
}

#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic; `held` is always an object (see `read`), so writing a field cannot panic either")]
fn credential(tokens: &Value, mut held: Value) -> Value {
    held["access_token"] = tokens["access_token"].clone();
    if tokens["refresh_token"].is_string() {
        held["refresh_token"] = tokens["refresh_token"].clone();
    }
    held["expires_at"] = json!(now() + tokens["expires_in"].as_u64().unwrap_or(3600));
    held
}

/// Signs in to the server at `url` and saves the credential.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
pub fn sign_in(url: &str, state_dir: &str) -> Result<(), String> {
    let base = base(url)?;
    let mut held = read(state_dir, &base);
    if !held["client_id"].is_string() || !held["client_secret"].is_string() {
        let registration = json!({
            "client_name": "Factory plant",
            "grant_types": [DEVICE_GRANT, "refresh_token"],
            "token_endpoint_auth_method": "client_secret_post",
        });
        let client = request(&format!("{base}/oauth/register"), None, Some(&registration))?;
        held = json!({ "client_id": client["client_id"], "client_secret": client["client_secret"], "device_id": device_id() });
        if !held["client_id"].is_string() || !held["client_secret"].is_string() {
            return Err("the server registered no client".into());
        }
        save(state_dir, &base, &held)?;
    }
    let text = |name: &str| held[name].as_str().unwrap_or_default().to_string();
    let (client_id, client_secret, device) = (text("client_id"), text("client_secret"), text("device_id"));

    let grant = request(&format!("{base}/oauth/device/code"), Some(&[("client_id", &client_id), ("device_id", &device)]), None)?;
    let (Some(device_code), Some(code)) = (grant["device_code"].as_str(), grant["user_code"].as_str()) else {
        return Err("the server gave no code to approve".into());
    };
    let page = grant["verification_uri"].as_str().or(grant["verification_url"].as_str()).unwrap_or(&base);
    println!("Open {page} and enter the code {code}");

    // Asked until the person approves or denies, slower when the server says so. The grant itself is the wait.
    let mut wait = grant["interval"].as_u64().unwrap_or(5);
    let form = [("grant_type", DEVICE_GRANT), ("device_code", device_code), ("client_id", &client_id), ("client_secret", &client_secret)];
    let tokens = loop {
        std::thread::sleep(Duration::from_secs(wait));
        match request(&format!("{base}/oauth/token"), Some(&form), None) {
            Ok(tokens) if tokens["access_token"].is_string() => break tokens,
            Ok(_) => return Err("the server's answer was not understood".into()),
            Err(why) if why == "authorization_pending" => {}
            Err(why) if why == "slow_down" => wait += 5,
            Err(why) => return Err(format!("the server refused the sign-in ({why})")),
        }
    };
    save(state_dir, &base, &credential(&tokens, held))?;
    println!("Signed in to {base}.");
    Ok(())
}

/// An access token for the server at `url` with at least half a minute left, or
/// none when the plant is not signed in. One about to expire is refreshed first.
#[expect(clippy::indexing_slicing, reason = "serde_json lookups by key give Null for a missing key, never panic")]
pub fn token(url: &str, state_dir: &str) -> Option<String> {
    let base = base(url).ok()?;
    let held = read(state_dir, &base);
    if held["expires_at"].as_u64().is_some_and(|at| at > now() + 30) {
        return held["access_token"].as_str().map(str::to_string);
    }
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", held["refresh_token"].as_str()?),
        ("client_id", held["client_id"].as_str()?),
        ("client_secret", held["client_secret"].as_str()?),
    ];
    match request(&format!("{base}/oauth/token"), Some(&form), None) {
        Ok(tokens) if tokens["access_token"].is_string() => {
            let held = credential(&tokens, held);
            if let Err(why) = save(state_dir, &base, &held) {
                eprintln!("sign-in: {why}");
            }
            held["access_token"].as_str().map(str::to_string)
        }
        Ok(_) => None,
        Err(why) => {
            eprintln!("sign-in: cannot refresh the sign-in for {base} ({why})");
            None
        }
    }
}
