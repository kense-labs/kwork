//! Real GitHub account authentication, profile sync, cached avatar rendering, and
//! private (`0o600`) local persistence for Kwork Settings -> Account.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use gpui::{Image, ImageFormat};
use kui::primitives::pro_icons::pro_symbol;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::remote_link::now_epoch_ms;

pub const GITHUB_API_BASE: &str = "https://api.github.com";
pub const KWORK_GITHUB_REPO: &str = "kense-labs/kwork";
pub const KWORK_GITHUB_REPO_URL: &str = "https://github.com/kense-labs/kwork";
pub const GITHUB_TOKEN_CREATE_URL: &str =
    "https://github.com/settings/tokens/new?scopes=read:user,user:email,repo&description=Kwork+Desktop";
pub const GITHUB_DEVICE_URL: &str = "https://github.com/login/device";

const MAX_AVATAR_BYTES: usize = 2 * 1024 * 1024;

const SVG_GITHUB_MARK: &str = r#"<path fill="currentColor" fill-rule="evenodd" clip-rule="evenodd" d="M12 2C6.477 2 2 6.484 2 12.017c0 4.425 2.865 8.18 6.839 9.504.5.092.682-.217.682-.483 0-.237-.008-.868-.013-1.703-2.782.605-3.369-1.343-3.369-1.343-.454-1.158-1.11-1.466-1.11-1.466-.908-.62.069-.608.069-.608 1.003.07 1.53 1.032 1.53 1.032.892 1.53 2.341 1.088 2.91.832.092-.647.35-1.088.636-1.338-2.22-.253-4.555-1.113-4.555-4.951 0-1.093.39-1.988 1.029-2.688-.103-.253-.446-1.272.098-2.65 0 0 .84-.27 2.75 1.026A9.564 9.564 0 0 1 12 6.844a9.59 9.59 0 0 1 2.504.337c1.909-1.296 2.747-1.027 2.747-1.027.546 1.379.202 2.398.1 2.651.64.7 1.028 1.595 1.028 2.688 0 3.848-2.339 4.695-4.566 4.943.359.309.678.92.678 1.855 0 1.338-.012 2.419-.012 2.747 0 .268.18.58.688.482A10.02 10.02 0 0 0 22 12.017C22 6.484 17.522 2 12 2Z"/>"#;
const SVG_STAR_OUTLINE: &str = r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M12 2.8l2.85 5.77 6.37.93-4.61 4.49 1.09 6.34L12 17.34 6.3 20.33l1.09-6.34-4.61-4.49 6.37-.93L12 2.8z"/>"#;
const SVG_STAR_FILLED: &str = r#"<path fill="currentColor" d="M12 2.5l2.92 5.91 6.53.95-4.72 4.6 1.11 6.5L12 17.39 6.16 20.46l1.11-6.5-4.72-4.6 6.53-.95L12 2.5z"/>"#;

pub fn render_github_mark_icon(side: f32, color: gpui::Hsla) -> gpui::AnyElement {
    pro_symbol("0 0 24 24", SVG_GITHUB_MARK, side, color)
}

pub fn render_star_icon(side: f32, filled: bool, color: gpui::Hsla) -> gpui::AnyElement {
    pro_symbol(
        "0 0 24 24",
        if filled { SVG_STAR_FILLED } else { SVG_STAR_OUTLINE },
        side,
        color,
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubAuthSource {
    #[default]
    GhCli,
    Token,
}

impl GitHubAuthSource {
    pub fn label(self, loc: crate::ui_primitives::UiLocale) -> &'static str {
        match self {
            Self::GhCli => "GitHub CLI",
            Self::Token => loc.pick("个人访问令牌", "Personal Access Token"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubAccountProfile {
    pub login: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub public_repos: u64,
    #[serde(default)]
    pub followers: u64,
    #[serde(default)]
    pub auth_source: GitHubAuthSource,
    #[serde(default)]
    pub synced_ms: u64,
}

impl GitHubAccountProfile {
    pub fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.login)
    }

    pub fn subtitle(&self) -> String {
        self.email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("@{}", self.login))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubDevicePrompt {
    pub user_code: String,
    pub verification_uri: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitHubAuthStatus {
    SignedOut,
    Authenticating,
    DeviceCodeReady(GitHubDevicePrompt),
    SignedIn(GitHubAccountProfile),
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedGitHubAccount {
    #[serde(default)]
    pub profile: Option<GitHubAccountProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default)]
    pub signed_out_explicitly: bool,
    #[serde(default = "default_true")]
    pub sync_to_agent_space: bool,
}

fn default_true() -> bool {
    true
}

impl Default for PersistedGitHubAccount {
    fn default() -> Self {
        Self {
            profile: None,
            token: None,
            signed_out_explicitly: false,
            sync_to_agent_space: true,
        }
    }
}

/// Decoded avatar payload returned across the bridge thread boundary.
#[derive(Clone, Debug)]
pub struct CachedAvatarPayload {
    pub format: ImageFormat,
    pub bytes: Vec<u8>,
}

impl CachedAvatarPayload {
    pub fn into_gpui_image(self) -> Arc<Image> {
        Arc::new(Image::from_bytes(self.format, self.bytes))
    }
}

pub fn account_file_path(chat_dir: &Path) -> PathBuf {
    chat_dir.join("github_account.json")
}

pub fn avatar_cache_path(chat_dir: &Path) -> PathBuf {
    chat_dir.join("github_avatar.bin")
}

#[cfg(unix)]
fn enforce_private_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn enforce_private_mode(_path: &Path) {}

pub fn load_persisted_account(chat_dir: &Path) -> PersistedGitHubAccount {
    let path = account_file_path(chat_dir);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return PersistedGitHubAccount::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_persisted_account(chat_dir: &Path, data: &PersistedGitHubAccount) -> Result<()> {
    std::fs::create_dir_all(chat_dir)
        .with_context(|| format!("create {}", chat_dir.display()))?;
    let path = account_file_path(chat_dir);
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(data)?;
    std::fs::write(&tmp, &bytes).with_context(|| format!("write {}", tmp.display()))?;
    enforce_private_mode(&tmp);
    std::fs::rename(&tmp, &path).with_context(|| format!("replace {}", path.display()))?;
    enforce_private_mode(&path);
    Ok(())
}

pub fn sign_out_persisted_account(chat_dir: &Path) -> Result<()> {
    let prev = load_persisted_account(chat_dir);
    let next = PersistedGitHubAccount {
        profile: None,
        token: None,
        signed_out_explicitly: true,
        sync_to_agent_space: prev.sync_to_agent_space,
    };
    save_persisted_account(chat_dir, &next)?;
    let _ = std::fs::remove_file(avatar_cache_path(chat_dir));
    Ok(())
}

pub fn load_cached_avatar(chat_dir: &Path) -> Option<CachedAvatarPayload> {
    let bytes = std::fs::read(avatar_cache_path(chat_dir)).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_AVATAR_BYTES {
        return None;
    }
    let format = detect_gpui_image_format(&bytes)?;
    Some(CachedAvatarPayload { format, bytes })
}

pub fn save_cached_avatar(chat_dir: &Path, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() > MAX_AVATAR_BYTES {
        return;
    }
    if std::fs::create_dir_all(chat_dir).is_ok() {
        let path = avatar_cache_path(chat_dir);
        if std::fs::write(&path, bytes).is_ok() {
            enforce_private_mode(&path);
        }
    }
}

fn detect_gpui_image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some(ImageFormat::Png),
        image::ImageFormat::Jpeg => Some(ImageFormat::Jpeg),
        image::ImageFormat::WebP => Some(ImageFormat::Webp),
        image::ImageFormat::Gif => Some(ImageFormat::Gif),
        image::ImageFormat::Bmp => Some(ImageFormat::Bmp),
        _ => None,
    }
}

/// Probe whether the GitHub CLI (`gh`) is installed on PATH.
pub fn probe_gh_cli_installed() -> bool {
    Command::new("gh")
        .env("PATH", crate::kar_bridge::augmented_path_os())
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Read an active GitHub token from `gh` CLI if the user is already authenticated.
pub fn read_gh_cli_token() -> Option<String> {
    for args in [
        &["auth", "token", "--hostname", "github.com"][..],
        &["auth", "token"][..],
    ] {
        if let Ok(out) = Command::new("gh")
            .env("PATH", crate::kar_bridge::augmented_path_os())
            .args(args)
            .output()
            && out.status.success()
        {
            let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    None
}

/// Parse a GitHub one-time device code (`XXXX-XXXX`) and verification URL from `gh auth login --web` output.
pub fn parse_gh_device_prompt(output: &str) -> Option<GitHubDevicePrompt> {
    let mut code: Option<String> = None;
    let mut uri: Option<String> = None;

    for token in output.split_whitespace() {
        let clean = token.trim_matches(|c: char| matches!(c, ',' | '.' | ':' | ';' | '!' | '"' | '\''));
        if uri.is_none() && clean.starts_with("https://github.com/login/device") {
            uri = Some(clean.to_owned());
        }
        if code.is_none() && is_device_code_shape(clean) {
            code = Some(clean.to_owned());
        }
    }

    code.map(|user_code| GitHubDevicePrompt {
        user_code,
        verification_uri: uri.unwrap_or_else(|| GITHUB_DEVICE_URL.to_owned()),
    })
}

fn is_device_code_shape(token: &str) -> bool {
    let Some((left, right)) = token.split_once('-') else {
        return false;
    };
    left.len() == 4
        && right.len() == 4
        && left
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && right
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub fn parse_github_user_json(
    body: &str,
    email_fallback: Option<String>,
    auth_source: GitHubAuthSource,
    synced_ms: u64,
) -> Result<GitHubAccountProfile> {
    let val: Value = serde_json::from_str(body).context("解析 GitHub 用户资料 JSON 失败")?;
    let login = val
        .get("login")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .context("GitHub 响应中缺少 login 字段")?
        .to_owned();
    let non_empty_str = |key: &str| {
        val.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let email = non_empty_str("email").or(email_fallback);
    let html_url = non_empty_str("html_url")
        .unwrap_or_else(|| format!("https://github.com/{login}"));

    Ok(GitHubAccountProfile {
        login,
        name: non_empty_str("name"),
        email,
        avatar_url: non_empty_str("avatar_url"),
        html_url,
        bio: non_empty_str("bio"),
        public_repos: val.get("public_repos").and_then(Value::as_u64).unwrap_or(0),
        followers: val.get("followers").and_then(Value::as_u64).unwrap_or(0),
        auth_source,
        synced_ms,
    })
}

fn parse_primary_verified_email(body: &str) -> Option<String> {
    let arr = serde_json::from_str::<Value>(body).ok()?.as_array()?.clone();
    arr.iter()
        .find(|e| {
            e.get("primary").and_then(Value::as_bool) == Some(true)
                && e.get("verified").and_then(Value::as_bool) == Some(true)
        })
        .or_else(|| {
            arr.iter()
                .find(|e| e.get("verified").and_then(Value::as_bool) == Some(true))
        })
        .or_else(|| arr.first())
        .and_then(|e| e.get("email").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Fetch and verify the authenticated GitHub user's profile from the GitHub REST API.
pub async fn fetch_github_profile_from_api(
    api_base: &str,
    token: &str,
    source: GitHubAuthSource,
) -> Result<GitHubAccountProfile> {
    let clean_token = token.trim();
    if clean_token.is_empty() {
        bail!("请先输入有效的 GitHub 访问令牌");
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("Kwork-Desktop/0.1")
        .build()
        .context("创建 HTTP 客户端失败")?;

    let base = api_base.trim_end_matches('/');
    let resp = client
        .get(format!("{base}/user"))
        .header("Authorization", format!("Bearer {clean_token}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("无法连接 GitHub 服务：{}", e.without_url()))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        bail!("GitHub 凭证无效或已过期，请重新登录");
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        bail!("GitHub 接口权限不足或触发频率限制，请稍后重试");
    }
    if !status.is_success() {
        bail!("GitHub 返回异常状态 ({})", status.as_u16());
    }

    let mut profile = parse_github_user_json(&body, None, source, now_epoch_ms())?;

    // Best-effort primary email lookup when the public profile email is hidden.
    if profile.email.is_none()
        && let Ok(email_resp) = client
            .get(format!("{base}/user/emails"))
            .header("Authorization", format!("Bearer {clean_token}"))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
        && email_resp.status().is_success()
        && let Ok(email_body) = email_resp.text().await
    {
        profile.email = parse_primary_verified_email(&email_body);
    }

    Ok(profile)
}

/// Read-only check whether the authenticated GitHub user has starred `repo` (`owner/name`).
pub async fn check_repo_starred(api_base: &str, token: &str, repo: &str) -> Option<bool> {
    let clean_token = token.trim();
    if clean_token.is_empty() || !repo.contains('/') {
        return None;
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("Kwork-Desktop/0.1")
        .build()
        .ok()?;
    let base = api_base.trim_end_matches('/');
    let resp = client
        .get(format!("{base}/user/starred/{repo}"))
        .header("Authorization", format!("Bearer {clean_token}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?;
    match resp.status() {
        reqwest::StatusCode::NO_CONTENT => Some(true),
        reqwest::StatusCode::NOT_FOUND => Some(false),
        _ => None,
    }
}

/// Explicitly star `repo` (`owner/name`) ONLY when directly triggered by a user click.
pub async fn star_repo_with_user_consent(api_base: &str, token: &str, repo: &str) -> Result<()> {
    let clean_token = token.trim();
    if clean_token.is_empty() {
        bail!("未找到有效的 GitHub 登录凭证");
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("Kwork-Desktop/0.1")
        .build()
        .context("创建 HTTP 客户端失败")?;
    let base = api_base.trim_end_matches('/');
    let resp = client
        .put(format!("{base}/user/starred/{repo}"))
        .header("Authorization", format!("Bearer {clean_token}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("Content-Length", "0")
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("无法连接 GitHub 服务：{}", e.without_url()))?;
    match resp.status() {
        reqwest::StatusCode::NO_CONTENT | reqwest::StatusCode::OK => Ok(()),
        reqwest::StatusCode::UNAUTHORIZED => bail!("GitHub 凭证已过期，请重新登录"),
        reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::NOT_FOUND => {
            bail!("当前令牌缺少 public_repo 权限，已为你打开 Kwork GitHub 页面")
        }
        other => bail!("GitHub 返回异常状态 ({})", other.as_u16()),
    }
}

/// Download a GitHub user avatar over HTTPS and return validated GPUI image bytes.
pub async fn fetch_avatar_bytes(url: &str) -> Option<CachedAvatarPayload> {
    let clean = url.trim();
    if !clean.starts_with("https://") {
        return None;
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("Kwork-Desktop/0.1")
        .build()
        .ok()?;
    let resp = client.get(clean).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() > MAX_AVATAR_BYTES {
        return None;
    }
    let raw = bytes.to_vec();
    let format = detect_gpui_image_format(&raw)?;
    Some(CachedAvatarPayload { format, bytes: raw })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        http::{HeaderMap, StatusCode},
        routing::get,
    };

    #[test]
    fn parses_gh_device_login_code_and_url() {
        let sample = "\
! First copy your one-time code: 9F2A-7C4E
Press Enter to open https://github.com/login/device in your browser... ";
        let parsed = parse_gh_device_prompt(sample).expect("device prompt");
        assert_eq!(parsed.user_code, "9F2A-7C4E");
        assert_eq!(parsed.verification_uri, "https://github.com/login/device");

        assert!(parse_gh_device_prompt("no code here 12345").is_none());
        assert!(parse_gh_device_prompt("lower-case abcd-1234").is_none());
    }

    #[test]
    fn parses_github_user_profile_with_missing_optional_fields() {
        let raw = r#"{"login":"octocat","name":null,"email":"","avatar_url":null,"public_repos":42,"followers":7}"#;
        let p = parse_github_user_json(raw, None, GitHubAuthSource::GhCli, 1234).unwrap();
        assert_eq!(p.login, "octocat");
        assert_eq!(p.display_name(), "octocat");
        assert_eq!(p.subtitle(), "@octocat");
        assert_eq!(p.html_url, "https://github.com/octocat");
        assert_eq!(p.public_repos, 42);
        assert_eq!(p.followers, 7);

        let full = r#"{"login":"lin","name":"林志霄","email":"lin@example.com","html_url":"https://github.com/lin","bio":"Builder"}"#;
        let p2 = parse_github_user_json(full, None, GitHubAuthSource::Token, 5678).unwrap();
        assert_eq!(p2.display_name(), "林志霄");
        assert_eq!(p2.subtitle(), "lin@example.com");
        assert_eq!(p2.bio.as_deref(), Some("Builder"));

        assert!(parse_github_user_json("not json", None, GitHubAuthSource::Token, 0).is_err());
        assert!(parse_github_user_json("{}", None, GitHubAuthSource::Token, 0).is_err());
    }

    #[test]
    fn private_persistence_round_trip_corrupt_recovery_and_sign_out() {
        let tmp = tempfile::tempdir().unwrap();
        let data = PersistedGitHubAccount {
            profile: Some(GitHubAccountProfile {
                login: "leon".into(),
                name: Some("Leon".into()),
                email: Some("leon@example.com".into()),
                avatar_url: None,
                html_url: "https://github.com/leon".into(),
                bio: None,
                public_repos: 12,
                followers: 3,
                auth_source: GitHubAuthSource::Token,
                synced_ms: 999,
            }),
            token: Some("ghp_example_secret_12345".into()),
            signed_out_explicitly: false,
            sync_to_agent_space: true,
        };
        save_persisted_account(tmp.path(), &data).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(account_file_path(tmp.path()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "account file must be owner-only 0600");
        }
        let loaded = load_persisted_account(tmp.path());
        assert_eq!(loaded, data);

        // Sign out clears credentials & sets explicit flag so startup won't silently re-auth.
        sign_out_persisted_account(tmp.path()).unwrap();
        let after_out = load_persisted_account(tmp.path());
        assert!(after_out.profile.is_none());
        assert!(after_out.token.is_none());
        assert!(after_out.signed_out_explicitly);

        // Corrupt JSON recovers gracefully to default without panicking.
        std::fs::write(account_file_path(tmp.path()), "{corrupt json").unwrap();
        let recovered = load_persisted_account(tmp.path());
        assert!(recovered.profile.is_none());
        assert!(!recovered.signed_out_explicitly);
    }

    #[tokio::test]
    async fn live_http_e2e_github_profile_fetch_email_fallback_and_401_rejection() {
        let app = Router::new()
            .route(
                "/user",
                get(|headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth == "Bearer valid-test-token" {
                        (
                            StatusCode::OK,
                            r#"{"login":"joey","name":"Joey","email":null,"avatar_url":"https://avatars.githubusercontent.com/u/1","html_url":"https://github.com/joey","public_repos":19,"followers":5}"#,
                        )
                    } else {
                        (StatusCode::UNAUTHORIZED, r#"{"message":"Bad credentials"}"#)
                    }
                }),
            )
            .route(
                "/user/emails",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"[{"email":"secondary@example.com","primary":false,"verified":true},{"email":"joey@kwork.dev","primary":true,"verified":true}]"#,
                    )
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        let ok = fetch_github_profile_from_api(&base, "valid-test-token", GitHubAuthSource::Token)
            .await
            .expect("valid profile");
        assert_eq!(ok.login, "joey");
        assert_eq!(ok.display_name(), "Joey");
        assert_eq!(ok.email.as_deref(), Some("joey@kwork.dev"));
        assert_eq!(ok.public_repos, 19);

        let err = fetch_github_profile_from_api(&base, "bad-secret-tok", GitHubAuthSource::Token)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("无效") || msg.contains("过期"));
        assert!(
            !msg.contains("bad-secret-tok"),
            "error must never leak raw token"
        );

        server.abort();
    }

    #[tokio::test]
    async fn explicit_user_consented_star_and_readonly_check_work() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let starred = Arc::new(AtomicBool::new(false));
        let starred_get = starred.clone();
        let starred_put = starred.clone();

        let app = Router::new().route(
            "/user/starred/kense-labs/kwork",
            get(move |headers: HeaderMap| {
                let st = starred_get.clone();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != "Bearer ok-tok" {
                        return StatusCode::UNAUTHORIZED;
                    }
                    if st.load(Ordering::SeqCst) {
                        StatusCode::NO_CONTENT
                    } else {
                        StatusCode::NOT_FOUND
                    }
                }
            })
            .put(move |headers: HeaderMap| {
                let st = starred_put.clone();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth == "Bearer ok-tok" {
                        st.store(true, Ordering::SeqCst);
                        StatusCode::NO_CONTENT
                    } else {
                        StatusCode::FORBIDDEN
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        // Read-only check starts unstarred and NEVER mutates state
        assert_eq!(check_repo_starred(&base, "ok-tok", KWORK_GITHUB_REPO).await, Some(false));
        assert!(!starred.load(Ordering::SeqCst));

        // Missing scope fails gracefully
        assert!(star_repo_with_user_consent(&base, "readonly-tok", KWORK_GITHUB_REPO).await.is_err());
        assert!(!starred.load(Ordering::SeqCst));

        // Explicit user click stars repo
        star_repo_with_user_consent(&base, "ok-tok", KWORK_GITHUB_REPO)
            .await
            .expect("explicit star succeeds");
        assert_eq!(check_repo_starred(&base, "ok-tok", KWORK_GITHUB_REPO).await, Some(true));

        server.abort();
    }
}
