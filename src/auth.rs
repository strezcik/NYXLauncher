//! Microsoft account sign-in for Minecraft: device code flow, Xbox Live, XSTS, Minecraft profile.

use crate::launch::{now_secs, Account};
use reqwest::blocking::Client;
use serde_json::{json, Value};

const DEVICE_CODE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const SCOPE: &str = "XboxLive.signin offline_access";

pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
}

pub struct MsToken {
    pub access_token: String,
    pub refresh_token: String,
}

pub enum PollResult {
    Pending,
    SlowDown,
    Success(MsToken),
}

fn parse_token(v: &Value) -> Result<MsToken, String> {
    let access = v["access_token"]
        .as_str()
        .ok_or("Microsoft did not return a token.")?
        .to_string();
    let refresh = v["refresh_token"].as_str().unwrap_or("").to_string();
    Ok(MsToken {
        access_token: access,
        refresh_token: refresh,
    })
}

/// Step 1: ask Microsoft for a short code the user types at microsoft.com/link.
pub fn start_device_code(client: &Client, client_id: &str) -> Result<DeviceCode, String> {
    let resp = client
        .post(DEVICE_CODE_URL)
        .form(&[("client_id", client_id), ("scope", SCOPE)])
        .send()
        .map_err(|e| format!("Could not reach Microsoft: {e}"))?;
    let status = resp.status();
    let text = resp.text().map_err(|e| format!("{e}"))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(v["error_description"]
            .as_str()
            .unwrap_or("Microsoft refused the sign-in request. Check the client ID in Settings.")
            .to_string());
    }
    Ok(DeviceCode {
        device_code: v["device_code"].as_str().unwrap_or("").to_string(),
        user_code: v["user_code"].as_str().unwrap_or("").to_string(),
        verification_uri: v["verification_uri"]
            .as_str()
            .unwrap_or("https://www.microsoft.com/link")
            .to_string(),
        interval: v["interval"].as_u64().unwrap_or(5).max(2),
    })
}

/// Step 2: poll Microsoft until the user finishes signing in.
pub fn poll_device_token(
    client: &Client,
    client_id: &str,
    device_code: &str,
) -> Result<PollResult, String> {
    let resp = client
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", client_id),
            ("device_code", device_code),
        ])
        .send()
        .map_err(|e| format!("Could not reach Microsoft: {e}"))?;
    let status = resp.status();
    let text = resp.text().map_err(|e| format!("{e}"))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(PollResult::Success(parse_token(&v)?));
    }
    match v["error"].as_str() {
        Some("authorization_pending") => Ok(PollResult::Pending),
        Some("slow_down") => Ok(PollResult::SlowDown),
        Some("authorization_declined") | Some("access_denied") => {
            Err("Sign-in was declined.".to_string())
        }
        Some("expired_token") | Some("code_expired") => {
            Err("The sign-in code expired. Try again.".to_string())
        }
        _ => Err(v["error_description"]
            .as_str()
            .unwrap_or("Microsoft sign-in failed.")
            .to_string()),
    }
}

pub fn refresh_ms_token(
    client: &Client,
    client_id: &str,
    refresh_token: &str,
) -> Result<MsToken, String> {
    let resp = client
        .post(TOKEN_URL)
        .form(&[
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", SCOPE),
        ])
        .send()
        .map_err(|e| format!("Could not reach Microsoft: {e}"))?;
    let status = resp.status();
    let text = resp.text().map_err(|e| format!("{e}"))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(v["error_description"]
            .as_str()
            .unwrap_or("The saved Microsoft session is no longer valid.")
            .to_string());
    }
    let mut tok = parse_token(&v)?;
    if tok.refresh_token.is_empty() {
        tok.refresh_token = refresh_token.to_string();
    }
    Ok(tok)
}

/// Turn a Microsoft access token into a full Minecraft account:
/// Xbox Live -> XSTS -> Minecraft login -> profile.
pub fn account_from_ms(
    client: &Client,
    ms_access_token: &str,
    ms_refresh_token: &str,
) -> Result<Account, String> {
    // Xbox Live user token.
    let resp = client
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .header("x-xbl-contract-version", "1")
        .header("Accept", "application/json")
        .json(&json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={ms_access_token}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .map_err(|e| format!("Xbox Live request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(format!("Xbox Live sign-in failed ({status})."));
    }
    let v: Value =
        serde_json::from_str(&text).map_err(|_| "Bad answer from Xbox Live.".to_string())?;
    let xbl = v["Token"]
        .as_str()
        .ok_or("Xbox Live returned no token.")?
        .to_string();
    let uhs = v["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let mut xuid = v["DisplayClaims"]["xui"][0]["xid"]
        .as_str()
        .unwrap_or("")
        .to_string();

    // XSTS token for Minecraft services.
    let resp = client
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .header("x-xbl-contract-version", "1")
        .header("Accept", "application/json")
        .json(&json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send()
        .map_err(|e| format!("Xbox request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if let Some(xerr) = v["XErr"].as_u64() {
            return Err(match xerr {
                2148916233 => "This Microsoft account has no Xbox profile. Create one at xbox.com first.".to_string(),
                2148916238 => "This is a child account. An adult must add it to a Microsoft family first.".to_string(),
                _ => format!("Xbox sign-in failed (code {xerr})."),
            });
        }
        return Err(format!("Xbox sign-in failed ({status})."));
    }
    let v: Value =
        serde_json::from_str(&text).map_err(|_| "Bad answer from Xbox.".to_string())?;
    let xsts = v["Token"]
        .as_str()
        .ok_or("Xbox returned no token.")?
        .to_string();
    if let Some(xid) = v["DisplayClaims"]["xui"][0]["xid"].as_str() {
        xuid = xid.to_string();
    }

    // Minecraft services login.
    let resp = client
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .header("Accept", "application/json")
        .json(&json!({ "identityToken": format!("XBL3.0 x={uhs};{xsts}") }))
        .send()
        .map_err(|e| format!("Minecraft login request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "Minecraft refused the login ({status}). This account may not own Minecraft: Java Edition."
        ));
    }
    let v: Value = serde_json::from_str(&text).map_err(|_| "Bad answer from Minecraft.".to_string())?;
    let mc_token = v["access_token"]
        .as_str()
        .ok_or("Minecraft returned no token.")?
        .to_string();
    let expires_in = v["expires_in"].as_u64().unwrap_or(86_400);

    // Profile: the player's name and UUID.
    let resp = client
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(&mc_token)
        .header("Accept", "application/json")
        .send()
        .map_err(|e| format!("Profile request failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if status.as_u16() == 404 {
        return Err("This Microsoft account does not own Minecraft: Java Edition.".to_string());
    }
    if !status.is_success() {
        return Err(format!("Could not read the Minecraft profile ({status})."));
    }
    let v: Value = serde_json::from_str(&text).map_err(|_| "Bad profile answer.".to_string())?;
    let uuid = v["id"].as_str().ok_or("Profile has no id.")?.to_string();
    let name = v["name"].as_str().ok_or("Profile has no name.")?.to_string();

    // Skin image: the profile lists it; ask the session server when it is missing.
    let mut skin_url = v["skins"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|s| s["state"].as_str() == Some("ACTIVE"))
                .or_else(|| list.first())
        })
        .and_then(|s| s["url"].as_str())
        .unwrap_or("")
        .to_string();
    if let Some(rest) = skin_url.strip_prefix("http://") {
        skin_url = format!("https://{rest}");
    }
    if skin_url.is_empty() {
        skin_url = fetch_session_skin(client, &uuid);
    }

    Ok(Account {
        uuid,
        name,
        access_token: mc_token,
        refresh_token: ms_refresh_token.to_string(),
        xuid: if xuid.is_empty() { "0".to_string() } else { xuid },
        expires_at: now_secs() + expires_in.saturating_sub(120),
        skin_url,
    })
}

/// Read the skin image URL from the Mojang session server for a player UUID.
pub fn fetch_session_skin(client: &Client, uuid: &str) -> String {
    let url = format!("https://sessionserver.mojang.com/session/minecraft/profile/{uuid}");
    let Ok(resp) = client.get(url).header("Accept", "application/json").send() else {
        return String::new();
    };
    if !resp.status().is_success() {
        return String::new();
    }
    let Ok(v) = resp.json::<Value>() else {
        return String::new();
    };
    let Some(props) = v["properties"].as_array() else {
        return String::new();
    };
    for p in props {
        if p["name"].as_str() != Some("textures") {
            continue;
        }
        let Some(val) = p["value"].as_str() else {
            continue;
        };
        let Some(bytes) = b64_decode(val) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let Ok(t) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if let Some(u) = t["textures"]["SKIN"]["url"].as_str() {
            if let Some(rest) = u.strip_prefix("http://") {
                return format!("https://{rest}");
            }
            return u.to_string();
        }
    }
    String::new()
}

/// Small base64 decoder for the textures property (standard alphabet, padded).
fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = (buf << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Error from renewing a session. If Microsoft already rotated the refresh token,
/// it is carried here so the caller can save it before showing the error.
pub struct AuthError {
    pub message: String,
    pub rotated_refresh: Option<String>,
}

impl AuthError {
    fn plain(message: String) -> Self {
        AuthError {
            message,
            rotated_refresh: None,
        }
    }
}

/// Make sure the Minecraft token is valid. Renews it with the refresh token when needed.
/// Returns the account and whether it changed.
pub fn ensure_fresh(
    client: &Client,
    client_id: &str,
    account: &Account,
) -> Result<(Account, bool), AuthError> {
    if !account.access_token.is_empty() && now_secs() + 60 < account.expires_at {
        return Ok((account.clone(), false));
    }
    if account.refresh_token.is_empty() {
        return Err(AuthError::plain("no saved refresh token".to_string()));
    }
    let ms = refresh_ms_token(client, client_id, &account.refresh_token).map_err(AuthError::plain)?;
    match account_from_ms(client, &ms.access_token, &ms.refresh_token) {
        Ok(mut fresh) => {
            if fresh.refresh_token.is_empty() {
                fresh.refresh_token = account.refresh_token.clone();
            }
            if fresh.uuid != account.uuid {
                fresh.uuid = account.uuid.clone();
            }
            Ok((fresh, true))
        }
        Err(e) => Err(AuthError {
            message: e,
            rotated_refresh: if ms.refresh_token.is_empty() {
                None
            } else {
                Some(ms.refresh_token)
            },
        }),
    }
}
