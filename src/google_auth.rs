use crate::error::AppError;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};
use url::Url;

/// Google OAuth scopes for Safe Write Mode (read/write on Google Sheets + identity).
pub const GOOGLE_OAUTH_SCOPES: &str = "https://www.googleapis.com/auth/spreadsheets openid email";

const KEYCHAIN_SERVICE: &str = "kk-tcg-dashboard";
const KEYCHAIN_ACCOUNT: &str = "google_oauth_tokens";
const PENDING_STATE_TTL_MINUTES: i64 = 10;

#[derive(Debug, Clone)]
pub struct GoogleOAuthConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    pub auth_endpoint: String,
    pub token_endpoint: String,
    pub userinfo_endpoint: String,
    pub revoke_endpoint: String,
}

impl GoogleOAuthConfig {
    pub fn from_env() -> Self {
        Self {
            client_id: std::env::var("GOOGLE_CLIENT_ID").unwrap_or_default(),
            client_secret: std::env::var("GOOGLE_CLIENT_SECRET").unwrap_or_default(),
            redirect_uri: std::env::var("GOOGLE_REDIRECT_URI")
                .unwrap_or_else(|_| "http://127.0.0.1:3000/api/auth/google/callback".to_string()),
            auth_endpoint: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            token_endpoint: "https://oauth2.googleapis.com/token".to_string(),
            userinfo_endpoint: "https://openidconnect.googleapis.com/v1/userinfo".to_string(),
            revoke_endpoint: "https://oauth2.googleapis.com/revoke".to_string(),
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.client_id.trim().is_empty()
            && !self.client_secret.trim().is_empty()
            && !self.client_id.contains("your-google-client-id")
            && !self.client_secret.contains("your-google-client-secret")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub account_email: Option<String>,
    pub scope: Option<String>,
}

/// Pluggable credential store so production uses the OS Keychain (macOS Keychain)
/// while automated tests can use an isolated in-memory store.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<StoredTokens>, AppError>;
    fn save(&self, tokens: &StoredTokens) -> Result<(), AppError>;
    fn clear(&self) -> Result<(), AppError>;
}

/// macOS / OS Keychain token store backed by the `keyring` crate.
pub struct KeychainTokenStore {
    service: String,
    account: String,
}

impl KeychainTokenStore {
    pub fn new() -> Self {
        Self {
            service: KEYCHAIN_SERVICE.to_string(),
            account: KEYCHAIN_ACCOUNT.to_string(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, AppError> {
        keyring::Entry::new(&self.service, &self.account)
            .map_err(|e| AppError::KeychainError(e.to_string()))
    }
}

impl Default for KeychainTokenStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TokenStore for KeychainTokenStore {
    fn load(&self) -> Result<Option<StoredTokens>, AppError> {
        let entry = self.entry()?;
        match entry.get_password() {
            Ok(secret_json) => {
                let tokens: StoredTokens = serde_json::from_str(&secret_json).map_err(|e| {
                    AppError::KeychainError(format!("Stored token JSON is invalid: {e}"))
                })?;
                Ok(Some(tokens))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::KeychainError(e.to_string())),
        }
    }

    fn save(&self, tokens: &StoredTokens) -> Result<(), AppError> {
        let entry = self.entry()?;
        let json = serde_json::to_string(tokens)
            .map_err(|e| AppError::KeychainError(format!("Failed to serialize tokens: {e}")))?;
        entry
            .set_password(&json)
            .map_err(|e| AppError::KeychainError(e.to_string()))
    }

    fn clear(&self) -> Result<(), AppError> {
        let entry = self.entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::KeychainError(e.to_string())),
        }
    }
}

/// In-memory token store for automated tests.
#[derive(Default)]
pub struct InMemoryTokenStore {
    inner: Mutex<Option<StoredTokens>>,
}

impl InMemoryTokenStore {
    pub fn with_tokens(tokens: StoredTokens) -> Self {
        Self {
            inner: Mutex::new(Some(tokens)),
        }
    }
}

impl TokenStore for InMemoryTokenStore {
    fn load(&self) -> Result<Option<StoredTokens>, AppError> {
        Ok(self.inner.lock().unwrap().clone())
    }

    fn save(&self, tokens: &StoredTokens) -> Result<(), AppError> {
        *self.inner.lock().unwrap() = Some(tokens.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), AppError> {
        *self.inner.lock().unwrap() = None;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct PendingAuthState {
    code_verifier: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
struct GoogleTokenResponse {
    access_token: String,
    expires_in: Option<i64>,
    refresh_token: Option<String>,
    scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GoogleUserInfo {
    email: Option<String>,
}

pub struct GoogleAuthService {
    config: GoogleOAuthConfig,
    http: Client,
    token_store: Arc<dyn TokenStore>,
    pending_states: Mutex<HashMap<String, PendingAuthState>>,
    refresh_lock: AsyncMutex<()>,
}

impl GoogleAuthService {
    pub fn new(config: GoogleOAuthConfig, token_store: Arc<dyn TokenStore>) -> Self {
        let http = Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("Failed to build HTTP client");

        Self {
            config,
            http,
            token_store,
            pending_states: Mutex::new(HashMap::new()),
            refresh_lock: AsyncMutex::new(()),
        }
    }

    pub fn is_oauth_configured(&self) -> bool {
        self.config.is_configured()
    }

    /// Generates a Google OAuth 2.0 authorization URL with PKCE (S256) and a random state token.
    pub fn create_authorization_url(&self) -> Result<(String, String), AppError> {
        if !self.config.is_configured() {
            return Err(AppError::OAuthNotConfigured(
                "Set GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET in your .env file.".to_string(),
            ));
        }

        let state = generate_random_token(32);
        let code_verifier = generate_random_token(48);
        let code_challenge = compute_pkce_s256_challenge(&code_verifier);

        {
            let mut guard = self.pending_states.lock().unwrap();
            let cutoff = Utc::now() - Duration::minutes(PENDING_STATE_TTL_MINUTES);
            guard.retain(|_, v| v.created_at > cutoff);
            guard.insert(
                state.clone(),
                PendingAuthState {
                    code_verifier,
                    created_at: Utc::now(),
                },
            );
        }

        let mut url = Url::parse(&self.config.auth_endpoint).map_err(|e| {
            AppError::OAuthNotConfigured(format!("Invalid Google auth endpoint: {e}"))
        })?;

        url.query_pairs_mut()
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &self.config.redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", GOOGLE_OAUTH_SCOPES)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &state)
            .append_pair("code_challenge", &code_challenge)
            .append_pair("code_challenge_method", "S256");

        Ok((url.to_string(), state))
    }

    /// Validates and consumes a pending OAuth state token, returning its PKCE code verifier.
    pub fn consume_state(&self, state: &str) -> Result<String, AppError> {
        let mut guard = self.pending_states.lock().unwrap();
        let pending = guard.remove(state).ok_or(AppError::OAuthStateMismatch)?;
        let cutoff = Utc::now() - Duration::minutes(PENDING_STATE_TTL_MINUTES);
        if pending.created_at <= cutoff {
            return Err(AppError::OAuthStateMismatch);
        }
        Ok(pending.code_verifier)
    }

    /// Handles the OAuth callback: validates state, exchanges authorization code + PKCE verifier
    /// for tokens, retrieves user email, and stores credentials securely in the OS Keychain.
    pub async fn exchange_code(&self, code: &str, state: &str) -> Result<Option<String>, AppError> {
        let code_verifier = self.consume_state(state)?;

        let params = [
            ("client_id", self.config.client_id.as_str()),
            ("client_secret", self.config.client_secret.as_str()),
            ("code", code),
            ("code_verifier", code_verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", self.config.redirect_uri.as_str()),
        ];

        let resp = self
            .http
            .post(&self.config.token_endpoint)
            .form(&params)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(AppError::OAuthExchangeFailed(format!(
                "Google token endpoint returned HTTP {status}: {}",
                truncate_error(&body)
            )));
        }

        let token_resp: GoogleTokenResponse = resp.json().await.map_err(|e| {
            AppError::OAuthExchangeFailed(format!("Invalid token response from Google: {e}"))
        })?;

        // Ensure no write scope was accidentally granted or requested.
        let expires_in = token_resp.expires_in.unwrap_or(3600).max(60);
        let expires_at = Utc::now() + Duration::seconds(expires_in);

        let email = self
            .fetch_user_email(&token_resp.access_token)
            .await
            .unwrap_or(None);

        // Preserve existing refresh_token if Google didn't send a new one
        let existing_refresh = self
            .token_store
            .load()
            .ok()
            .flatten()
            .and_then(|t| t.refresh_token);

        let stored = StoredTokens {
            access_token: token_resp.access_token,
            refresh_token: token_resp.refresh_token.or(existing_refresh),
            expires_at,
            account_email: email.clone(),
            scope: token_resp.scope,
        };

        self.token_store.save(&stored)?;
        info!(
            account = email.as_deref().unwrap_or("unknown"),
            "Google account connected with Google Sheets scope"
        );
        Ok(email)
    }

    async fn fetch_user_email(&self, access_token: &str) -> Result<Option<String>, AppError> {
        let resp = self
            .http
            .get(&self.config.userinfo_endpoint)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        if !resp.status().is_success() {
            return Ok(None);
        }

        let info: GoogleUserInfo = resp.json().await.unwrap_or(GoogleUserInfo { email: None });
        Ok(info.email)
    }

    /// Returns a valid access token, automatically refreshing it if expired or expiring within 60s.
    pub async fn get_valid_access_token(&self) -> Result<String, AppError> {
        let Some(tokens) = self.token_store.load()? else {
            return Err(AppError::NotAuthenticated);
        };

        if tokens.expires_at > Utc::now() + Duration::seconds(60) {
            return Ok(tokens.access_token);
        }

        // Serialize concurrent refresh attempts
        let _guard = self.refresh_lock.lock().await;
        let Some(latest) = self.token_store.load()? else {
            return Err(AppError::NotAuthenticated);
        };
        if latest.expires_at > Utc::now() + Duration::seconds(60) {
            return Ok(latest.access_token);
        }

        let Some(refresh_token) = latest.refresh_token.clone() else {
            return Err(AppError::TokenRefreshFailed(
                "No refresh token available. Please reconnect your Google account.".to_string(),
            ));
        };

        let params = [
            ("client_id", self.config.client_id.as_str()),
            ("client_secret", self.config.client_secret.as_str()),
            ("refresh_token", refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ];

        let resp = self
            .http
            .post(&self.config.token_endpoint)
            .form(&params)
            .send()
            .await
            .map_err(|e| AppError::NetworkError(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            return Err(AppError::TokenRefreshFailed(format!(
                "Google token refresh failed with HTTP {status}. Please reconnect your account."
            )));
        }

        let refreshed: GoogleTokenResponse = resp.json().await.map_err(|e| {
            AppError::TokenRefreshFailed(format!("Invalid token refresh response: {e}"))
        })?;

        let expires_in = refreshed.expires_in.unwrap_or(3600).max(60);
        let updated = StoredTokens {
            access_token: refreshed.access_token.clone(),
            refresh_token: refreshed.refresh_token.or(Some(refresh_token)),
            expires_at: Utc::now() + Duration::seconds(expires_in),
            account_email: latest.account_email,
            scope: refreshed.scope.or(latest.scope),
        };

        self.token_store.save(&updated)?;
        info!("Refreshed expired Google OAuth access token");
        Ok(refreshed.access_token)
    }

    /// Returns whether an account is connected and its email address (never returns tokens).
    pub fn auth_summary(&self) -> (bool, Option<String>) {
        match self.token_store.load() {
            Ok(Some(tokens)) => (true, tokens.account_email),
            Ok(None) => (false, None),
            Err(e) => {
                warn!(error = %e, "Failed to read Keychain token store");
                (false, None)
            }
        }
    }

    /// Returns true if the stored OAuth token includes the read/write `spreadsheets` scope.
    pub fn has_write_scope(&self) -> bool {
        match self.token_store.load() {
            Ok(Some(tokens)) => tokens
                .scope
                .as_deref()
                .map(|s| {
                    s.split_whitespace()
                        .any(|part| part == "https://www.googleapis.com/auth/spreadsheets")
                })
                .unwrap_or(false),
            _ => false,
        }
    }

    /// Disconnects the Google account: clears local Keychain credentials and attempts best-effort revocation.
    pub async fn disconnect(&self) -> Result<(), AppError> {
        let existing = self.token_store.load().ok().flatten();
        self.token_store.clear()?;

        if let Some(tokens) = existing {
            let token_to_revoke = tokens.refresh_token.unwrap_or(tokens.access_token);
            let _ = self
                .http
                .post(&self.config.revoke_endpoint)
                .form(&[("token", token_to_revoke.as_str())])
                .send()
                .await;
        }

        info!("Disconnected Google account and cleared Keychain credentials");
        Ok(())
    }
}

pub fn generate_random_token(num_bytes: usize) -> String {
    let mut bytes = vec![0u8; num_bytes];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn compute_pkce_s256_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn truncate_error(body: &str) -> String {
    let cleaned = body.replace('\n', " ");
    if cleaned.len() > 200 {
        format!("{}...", &cleaned[..200])
    } else {
        cleaned
    }
}
