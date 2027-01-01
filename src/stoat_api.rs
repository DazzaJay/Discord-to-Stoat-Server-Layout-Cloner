use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::{connect, Message};

use crate::models::{RateStatus, StoatCategory, StoatServerSummary};
use crate::rate_limit::{sleep_cancelable, RateLimiter};

pub struct StoatNodeInfo {
    pub ws_url: String,
    pub autumn_url: Option<String>,
}

pub struct StoatClient {
    agent: ureq::Agent,
    base_url: String,
    token: String,
    auth_header_name: &'static str,
    limiter: RateLimiter,
}

impl StoatClient {
    pub fn new(base_url: &str, api_key: &str, is_bot: bool) -> Self {
        let normalized = base_url.trim().trim_end_matches('/').to_string();
        let base_url = if normalized.is_empty() {
            "https://api.stoat.chat".to_string()
        } else {
            normalized
        };

        let mut builder = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .user_agent("DiscordToStoatCopier/0.1");

        if let Ok(tls) = ureq::native_tls::TlsConnector::new() {
            builder = builder.tls_connector(Arc::new(tls));
        }

        let agent = builder.build();

        Self {
            agent,
            base_url,
            token: api_key.trim().to_string(),
            auth_header_name: if is_bot {
                "x-bot-token"
            } else {
                "x-session-token"
            },
            limiter: RateLimiter::new(Duration::from_millis(350)),
        }
    }

    fn request_json(
        &mut self,
        method: &str,
        route_bucket: &str,
        path: &str,
        body: Option<&Value>,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<Value, String> {
        let url = format!("{}{}", self.base_url, path);
        let mut attempt = 0u32;

        loop {
            attempt += 1;
            self.limiter
                .wait_before_request(route_bucket, cancel, on_status)?;

            let req = self
                .agent
                .request(method, &url)
                .set(self.auth_header_name, &self.token);

            let resp = match body {
                Some(b) => req.send_json(b.clone()),
                None => req.call(),
            };

            match resp {
                Ok(ok_resp) => {
                    self.inspect_rate_headers(route_bucket, &ok_resp);
                    let text = ok_resp.into_string().unwrap_or_default();
                    if text.trim().is_empty() {
                        return Ok(Value::Null);
                    }
                    let parsed: Value = serde_json::from_str(&text)
                        .map_err(|e| format!("Stoat JSON parse error on {method} {path}: {e}"))?;
                    return Ok(parsed);
                }
                Err(ureq::Error::Status(429, err_resp)) => {
                    let header_retry = err_resp
                        .header("Retry-After")
                        .and_then(|v| parse_retry_duration(v));
                    let body_text = err_resp.into_string().unwrap_or_default();
                    let body_retry = serde_json::from_str::<Value>(&body_text)
                        .ok()
                        .and_then(|v| v.get("retry_after").and_then(|r| r.as_f64()))
                        .map(|val| {
                            // Stoat/Revolt JSON retry_after is typically milliseconds
                            if val >= 50.0 {
                                Duration::from_millis(val as u64)
                            } else {
                                Duration::from_secs_f64(val)
                            }
                        });

                    let wait_dur = body_retry
                        .or(header_retry)
                        .unwrap_or(Duration::from_secs(2))
                        .clamp(Duration::from_millis(300), Duration::from_secs(60))
                        + Duration::from_millis(150);

                    on_log(&format!(
                        "Stoat rate limit (429) on {method} {path} — waiting {:.2}s before retry...",
                        wait_dur.as_secs_f32()
                    ));
                    self.limiter.record_bucket_wait(route_bucket, wait_dur);
                    sleep_cancelable(wait_dur, cancel, "Stoat 429 cooldown", on_status)?;
                    if attempt >= 6 {
                        return Err(format!(
                            "Stoat rate limit persisted after {attempt} attempts on {method} {path}"
                        ));
                    }
                }
                Err(ureq::Error::Status(code, err_resp)) => {
                    let err_body = err_resp.into_string().unwrap_or_default();
                    return Err(format!("Stoat API error {code} on {method} {path}: {err_body}"));
                }
                Err(ureq::Error::Transport(t)) => {
                    return Err(format!("Stoat network error on {method} {path}: {t}"));
                }
            }
        }
    }

    fn inspect_rate_headers(&mut self, route_bucket: &str, resp: &ureq::Response) {
        let remaining = resp
            .header("X-RateLimit-Remaining")
            .and_then(|v| v.parse::<u64>().ok());
        let reset_after = resp
            .header("X-RateLimit-Reset-After")
            .and_then(parse_retry_duration);

        if matches!(remaining, Some(0)) {
            if let Some(dur) = reset_after {
                let capped = dur.clamp(Duration::from_millis(150), Duration::from_secs(60))
                    + Duration::from_millis(100);
                self.limiter.record_bucket_wait(route_bucket, capped);
            }
        }
    }

    pub fn fetch_node_info(
        &mut self,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<StoatNodeInfo, String> {
        let val = self.request_json("GET", "root", "/", None, cancel, on_log, on_status)?;
        let ws_url = val
            .get("ws")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Stoat API root response missing 'ws' WebSocket URL".to_string())?
            .to_string();
        let autumn_url = val
            .get("features")
            .and_then(|f| f.get("autumn"))
            .and_then(|a| a.get("url"))
            .and_then(|u| u.as_str())
            .map(|s| s.trim_end_matches('/').to_string());

        Ok(StoatNodeInfo { ws_url, autumn_url })
    }

    pub fn fetch_servers(
        &mut self,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<Vec<StoatServerSummary>, String> {
        // Verify credentials with GET /users/@me first so invalid tokens report clearly
        let _ = self.request_json("GET", "users_me", "/users/@me", None, cancel, on_log, on_status)?;

        let node = self.fetch_node_info(cancel, on_log, on_status)?;
        on_log(&format!("Connecting to Stoat gateway ({}) to list servers...", node.ws_url));

        let (mut socket, _) = connect(node.ws_url.as_str())
            .map_err(|e| format!("Failed connecting to Stoat WebSocket {}: {e}", node.ws_url))?;

        let auth_payload = json!({
            "type": "Authenticate",
            "token": self.token,
        });
        socket
            .send(Message::Text(auth_payload.to_string().into()))
            .map_err(|e| format!("Failed authenticating on Stoat WebSocket: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                let _ = socket.close(None);
                return Err("Cancelled while fetching Stoat servers.".to_string());
            }

            let msg = socket
                .read()
                .map_err(|e| format!("Stoat WebSocket read error: {e}"))?;

            if let Message::Text(txt) = msg {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    let event_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    if event_type == "Ready" {
                        let _ = socket.close(None);
                        let servers_val = val.get("servers").cloned().unwrap_or_else(|| json!([]));
                        let mut servers: Vec<StoatServerSummary> =
                            serde_json::from_value(servers_val)
                                .map_err(|e| format!("Failed parsing Stoat servers list: {e}"))?;
                        servers.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                        return Ok(servers);
                    } else if event_type == "Error" {
                        let _ = socket.close(None);
                        return Err(format!("Stoat gateway authentication error: {val}"));
                    }
                }
            }
        }

        let _ = socket.close(None);
        Err("Timed out waiting for Stoat Ready event with server list.".to_string())
    }

    pub fn fetch_server_by_id(
        &mut self,
        server_id: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<StoatServerSummary, String> {
        let val = self.request_json(
            "GET",
            "server_get",
            &format!("/servers/{server_id}"),
            None,
            cancel,
            on_log,
            on_status,
        )?;
        serde_json::from_value(val).map_err(|e| format!("Failed parsing Stoat server: {e}"))
    }

    pub fn create_role(
        &mut self,
        server_id: &str,
        name: &str,
        rank: Option<i64>,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<String, String> {
        let mut body = json!({ "name": truncate_name(name, 32) });
        if let Some(r) = rank {
            body["rank"] = json!(r);
        }
        let val = self.request_json(
            "POST",
            "server_roles",
            &format!("/servers/{server_id}/roles"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        val.get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("Stoat create_role response missing 'id': {val}"))
    }

    pub fn patch_role(
        &mut self,
        server_id: &str,
        role_id: &str,
        colour: Option<&str>,
        hoist: Option<bool>,
        rank: Option<i64>,
        permissions: Option<(u64, u64)>,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let mut body = json!({});
        if let Some(c) = colour {
            body["colour"] = json!(c);
        }
        if let Some(h) = hoist {
            body["hoist"] = json!(h);
        }
        if let Some(r) = rank {
            body["rank"] = json!(r);
        }
        if let Some((allow, deny)) = permissions {
            body["permissions"] = json!({
                "a": allow,
                "d": deny,
            });
        }
        let _ = self.request_json(
            "PATCH",
            "server_roles_patch",
            &format!("/servers/{server_id}/roles/{role_id}"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        Ok(())
    }

    pub fn set_server_default_permissions(
        &mut self,
        server_id: &str,
        permissions: u64,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let body = json!({ "permissions": permissions });
        let _ = self.request_json(
            "PUT",
            "server_perms_default",
            &format!("/servers/{server_id}/permissions/default"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        Ok(())
    }

    pub fn create_channel(
        &mut self,
        server_id: &str,
        channel_type: &str, // "Text" or "Voice"
        name: &str,
        description: Option<&str>,
        nsfw: bool,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<String, String> {
        let mut body = json!({
            "type": channel_type,
            "name": truncate_name(name, 32),
            "nsfw": nsfw,
        });
        if let Some(desc) = description {
            let trimmed = desc.trim();
            if !trimmed.is_empty() {
                body["description"] = json!(truncate_name(trimmed, 1024));
            }
        }
        let val = self.request_json(
            "POST",
            "server_channels",
            &format!("/servers/{server_id}/channels"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        val.get("_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("Stoat create_channel response missing '_id': {val}"))
    }

    pub fn set_channel_default_permissions(
        &mut self,
        channel_id: &str,
        allow: u64,
        deny: u64,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let body = json!({
            "permissions": {
                "allow": allow,
                "deny": deny,
            }
        });
        match self.request_json(
            "PUT",
            "channel_perms",
            &format!("/channels/{channel_id}/permissions/default"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        ) {
            Ok(_) => Ok(()),
            Err(_) => {
                // Fallback for older Revolt/Stoat API shapes taking flat permissions u64
                let fallback = json!({ "permissions": allow });
                let _ = self.request_json(
                    "PUT",
                    "channel_perms",
                    &format!("/channels/{channel_id}/permissions/default"),
                    Some(&fallback),
                    cancel,
                    on_log,
                    on_status,
                )?;
                Ok(())
            }
        }
    }

    pub fn set_channel_role_permissions(
        &mut self,
        channel_id: &str,
        role_id: &str,
        allow: u64,
        deny: u64,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let body = json!({
            "allow": allow,
            "deny": deny,
        });
        let _ = self.request_json(
            "PUT",
            "channel_perms",
            &format!("/channels/{channel_id}/permissions/{role_id}"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        Ok(())
    }

    pub fn patch_server(
        &mut self,
        server_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        icon_id: Option<&str>,
        banner_id: Option<&str>,
        categories: Option<&[StoatCategory]>,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let mut body = json!({});
        if let Some(n) = name {
            body["name"] = json!(truncate_name(n, 32));
        }
        if let Some(d) = description {
            body["description"] = json!(truncate_name(d, 1024));
        }
        if let Some(icon) = icon_id {
            body["icon"] = json!(icon);
        }
        if let Some(banner) = banner_id {
            body["banner"] = json!(banner);
        }
        if let Some(cats) = categories {
            body["categories"] = json!(cats);
        }
        let _ = self.request_json(
            "PATCH",
            "server_patch",
            &format!("/servers/{server_id}"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        Ok(())
    }

    pub fn upload_autumn(
        &mut self,
        autumn_url: &str,
        tag: &str,
        filename: &str,
        bytes: &[u8],
        content_type: &str,
        cancel: &AtomicBool,
        on_status: &dyn Fn(RateStatus),
    ) -> Result<String, String> {
        self.limiter
            .wait_before_request("autumn_upload", cancel, on_status)?;

        let boundary = "----DiscordToStoatBoundary987654321";
        let mut payload = Vec::with_capacity(bytes.len() + 256);
        let header = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
        );
        payload.write_all(header.as_bytes()).map_err(|e| e.to_string())?;
        payload.write_all(bytes).map_err(|e| e.to_string())?;
        let footer = format!("\r\n--{boundary}--\r\n");
        payload.write_all(footer.as_bytes()).map_err(|e| e.to_string())?;

        let url = format!("{}/{}", autumn_url.trim_end_matches('/'), tag);
        let resp = self
            .agent
            .post(&url)
            .set(self.auth_header_name, &self.token)
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send_bytes(&payload)
            .map_err(|e| format!("Autumn upload error ({url}): {e}"))?;

        let parsed: Value = resp
            .into_json()
            .map_err(|e| format!("Autumn JSON parse error: {e}"))?;
        parsed
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("Autumn upload missing 'id': {parsed}"))
    }

    pub fn create_emoji(
        &mut self,
        emoji_id: &str,
        name: &str,
        server_id: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let sanitized: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(32)
            .collect();
        let final_name = if sanitized.is_empty() {
            "emoji".to_string()
        } else {
            sanitized
        };
        let body = json!({
            "name": final_name,
            "parent": {
                "type": "Server",
                "id": server_id,
            },
            "nsfw": false,
        });
        let _ = self.request_json(
            "PUT",
            "custom_emoji",
            &format!("/custom/emoji/{emoji_id}"),
            Some(&body),
            cancel,
            on_log,
            on_status,
        )?;
        Ok(())
    }
}

fn parse_retry_duration(raw: &str) -> Option<Duration> {
    let trimmed = raw.trim();
    if trimmed.contains('.') {
        trimmed.parse::<f64>().ok().map(Duration::from_secs_f64)
    } else if let Ok(num) = trimmed.parse::<u64>() {
        if num >= 50 {
            Some(Duration::from_millis(num))
        } else {
            Some(Duration::from_secs(num))
        }
    } else {
        None
    }
}

fn truncate_name(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord_api::DiscordClient;

    #[test]
    #[ignore]
    fn https_tls_handshake_works_for_stoat_and_discord() {
        let cancel = AtomicBool::new(false);
        let mut stoat = StoatClient::new("https://api.stoat.chat", "dummy", true);
        let node = stoat
            .fetch_node_info(&cancel, &|_| {}, &|_| {})
            .expect("Stoat root GET / over HTTPS should succeed");
        assert!(
            node.ws_url.starts_with("wss://") || node.ws_url.starts_with("ws://"),
            "unexpected ws_url: {}",
            node.ws_url
        );

        let mut discord = DiscordClient::new("dummy", true);
        let err = discord
            .fetch_guilds(&cancel, &|_| {}, &|_| {})
            .expect_err("Dummy Discord token should fail with HTTP 401");
        assert!(
            err.contains("Discord API error 401"),
            "expected HTTP 401 from Discord over HTTPS, got: {err}"
        );
    }
}

