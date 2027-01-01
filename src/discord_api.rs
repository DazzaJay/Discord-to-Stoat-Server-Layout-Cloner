use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::models::{
    DiscordChannel, DiscordEmoji, DiscordGuildDetail, DiscordGuildSummary, DiscordRole, RateStatus,
};
use crate::rate_limit::{sleep_cancelable, RateLimiter};

const DISCORD_API_BASE: &str = "https://discord.com/api/v10";

pub struct DiscordClient {
    agent: ureq::Agent,
    auth_header: String,
    limiter: RateLimiter,
}

impl DiscordClient {
    pub fn new(api_key: &str, is_bot: bool) -> Self {
        let trimmed = api_key.trim();
        let auth_header = if is_bot {
            if trimmed.starts_with("Bot ") {
                trimmed.to_string()
            } else {
                format!("Bot {trimmed}")
            }
        } else {
            trimmed.to_string()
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
            auth_header,
            limiter: RateLimiter::new(Duration::from_millis(120)),
        }
    }

    fn get_json<T: DeserializeOwned>(
        &mut self,
        route_bucket: &str,
        path: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<T, String> {
        let url = format!("{DISCORD_API_BASE}{path}");
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            self.limiter
                .wait_before_request(route_bucket, cancel, on_status)?;

            let resp = self
                .agent
                .get(&url)
                .set("Authorization", &self.auth_header)
                .call();

            match resp {
                Ok(ok_resp) => {
                    self.inspect_rate_headers(route_bucket, &ok_resp);
                    let body: T = ok_resp
                        .into_json()
                        .map_err(|e| format!("Discord JSON parse error on {path}: {e}"))?;
                    return Ok(body);
                }
                Err(ureq::Error::Status(429, err_resp)) => {
                    let is_global = err_resp
                        .header("X-RateLimit-Global")
                        .map(|v| v.eq_ignore_ascii_case("true"))
                        .unwrap_or(false);
                    let header_retry = err_resp
                        .header("Retry-After")
                        .and_then(|v| v.parse::<f64>().ok());
                    let body_text = err_resp.into_string().unwrap_or_default();
                    let body_retry = serde_json::from_str::<Value>(&body_text)
                        .ok()
                        .and_then(|v| v.get("retry_after").and_then(|r| r.as_f64()));

                    let wait_secs = body_retry.or(header_retry).unwrap_or(2.0).clamp(0.25, 60.0);
                    let wait_dur = Duration::from_secs_f64(wait_secs + 0.15);

                    on_log(&format!(
                        "Discord rate limit (429) on {path} — waiting {:.2}s before retry...",
                        wait_dur.as_secs_f32()
                    ));
                    if is_global {
                        self.limiter.record_global_wait(wait_dur);
                    } else {
                        self.limiter.record_bucket_wait(route_bucket, wait_dur);
                    }
                    sleep_cancelable(wait_dur, cancel, "Discord 429 cooldown", on_status)?;
                    if attempt >= 6 {
                        return Err(format!("Discord rate limit persisted after {attempt} tries on {path}"));
                    }
                }
                Err(ureq::Error::Status(code, err_resp)) => {
                    let body = err_resp.into_string().unwrap_or_default();
                    return Err(format!("Discord API error {code} on {path}: {body}"));
                }
                Err(ureq::Error::Transport(t)) => {
                    return Err(format!("Discord network error on {path}: {t}"));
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
            .and_then(|v| v.parse::<f64>().ok());
        if matches!(remaining, Some(0)) {
            if let Some(secs) = reset_after {
                let dur = Duration::from_secs_f64((secs + 0.1).clamp(0.1, 60.0));
                self.limiter.record_bucket_wait(route_bucket, dur);
            }
        }
    }

    pub fn fetch_guilds(
        &mut self,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<Vec<DiscordGuildSummary>, String> {
        let mut all = Vec::new();
        let mut after: Option<String> = None;

        loop {
            let path = match &after {
                Some(last_id) => format!("/users/@me/guilds?limit=200&after={last_id}"),
                None => "/users/@me/guilds?limit=200".to_string(),
            };
            let batch: Vec<DiscordGuildSummary> =
                self.get_json("users_me_guilds", &path, cancel, on_log, on_status)?;
            let count = batch.len();
            if let Some(last) = batch.last() {
                after = Some(last.id.clone());
            }
            all.extend(batch);
            if count < 200 {
                break;
            }
        }

        all.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(all)
    }

    pub fn fetch_guild_detail(
        &mut self,
        guild_id: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<DiscordGuildDetail, String> {
        self.get_json(
            "guild_detail",
            &format!("/guilds/{guild_id}"),
            cancel,
            on_log,
            on_status,
        )
    }

    pub fn fetch_roles(
        &mut self,
        guild_id: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<Vec<DiscordRole>, String> {
        self.get_json(
            "guild_roles",
            &format!("/guilds/{guild_id}/roles"),
            cancel,
            on_log,
            on_status,
        )
    }

    pub fn fetch_channels(
        &mut self,
        guild_id: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<Vec<DiscordChannel>, String> {
        self.get_json(
            "guild_channels",
            &format!("/guilds/{guild_id}/channels"),
            cancel,
            on_log,
            on_status,
        )
    }

    pub fn fetch_emojis(
        &mut self,
        guild_id: &str,
        cancel: &AtomicBool,
        on_log: &dyn Fn(&str),
        on_status: &dyn Fn(RateStatus),
    ) -> Result<Vec<DiscordEmoji>, String> {
        self.get_json(
            "guild_emojis",
            &format!("/guilds/{guild_id}/emojis"),
            cancel,
            on_log,
            on_status,
        )
    }

    pub fn download_cdn_bytes(&self, url: &str) -> Result<(Vec<u8>, String), String> {
        let resp = self
            .agent
            .get(url)
            .call()
            .map_err(|e| format!("Failed downloading Discord CDN asset {url}: {e}"))?;
        let content_type = resp
            .header("Content-Type")
            .unwrap_or("image/png")
            .to_string();
        let mut buf = Vec::new();
        resp.into_reader()
            .take(10 * 1024 * 1024)
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed reading Discord CDN asset bytes: {e}"))?;
        Ok((buf, content_type))
    }
}
