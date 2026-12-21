use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use thiserror::Error;
use tracing::error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Invalid Google Sheets URL: {0}")]
    InvalidSpreadsheetUrl(String),

    #[error("Invalid spreadsheet ID: {0}")]
    InvalidSpreadsheetId(String),

    #[error("Google account is not connected. Please sign in from Settings.")]
    NotAuthenticated,

    #[error("Google OAuth is not configured on the server: {0}")]
    OAuthNotConfigured(String),

    #[error("OAuth state validation failed or expired. Please try signing in again.")]
    OAuthStateMismatch,

    #[error("Google OAuth authorization failed: {0}")]
    OAuthExchangeFailed(String),

    #[error("Failed to refresh Google access token: {0}")]
    TokenRefreshFailed(String),

    #[error("No Google Spreadsheet is configured yet. Paste your spreadsheet URL in Settings.")]
    SpreadsheetNotConfigured,

    #[error(
        "Permission denied: your Google account does not have read access to this spreadsheet."
    )]
    GooglePermissionDenied,

    #[error("Spreadsheet not found. Verify the URL or ID and ensure it has not been deleted.")]
    SpreadsheetNotFound,

    #[error("Google Sheets API rate limit reached. Please wait a moment and try again.")]
    GoogleRateLimited,

    #[error("Worksheet '{0}' was not found in the connected spreadsheet.")]
    WorksheetNotFound(String),

    #[error("Google Sheets API returned an error: {0}")]
    GoogleApiError(String),

    #[error("Network error while contacting Google: {0}")]
    NetworkError(String),

    #[error("Unexpected spreadsheet structure: {0}")]
    UnexpectedStructure(String),

    #[error("This worksheet ('{0}') is read-only to protect its formulas. Only Achats, Ventes, Frais, and Historique 2026 can be edited.")]
    WorksheetReadOnly(String),

    #[error("Your Google session is still read-only. Go to Settings, click Disconnect, and reconnect your Google account to grant edit permission.")]
    WriteScopeRequired,

    #[error("Conflict: row {0} was modified in Google Sheets since your last sync. Click Refresh and try again.")]
    RowConflict(usize),

    #[error("Invalid configuration value: {0}")]
    InvalidInput(String),

    #[error("Local storage error: {0}")]
    StorageError(String),

    #[error("Secure credential store (Keychain) error: {0}")]
    KeychainError(String),
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
    code: &'static str,
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::InvalidSpreadsheetUrl(_) => "INVALID_SPREADSHEET_URL",
            AppError::InvalidSpreadsheetId(_) => "INVALID_SPREADSHEET_ID",
            AppError::NotAuthenticated => "NOT_AUTHENTICATED",
            AppError::OAuthNotConfigured(_) => "OAUTH_NOT_CONFIGURED",
            AppError::OAuthStateMismatch => "OAUTH_STATE_MISMATCH",
            AppError::OAuthExchangeFailed(_) => "OAUTH_EXCHANGE_FAILED",
            AppError::TokenRefreshFailed(_) => "TOKEN_REFRESH_FAILED",
            AppError::SpreadsheetNotConfigured => "SPREADSHEET_NOT_CONFIGURED",
            AppError::GooglePermissionDenied => "GOOGLE_PERMISSION_DENIED",
            AppError::SpreadsheetNotFound => "SPREADSHEET_NOT_FOUND",
            AppError::GoogleRateLimited => "GOOGLE_RATE_LIMITED",
            AppError::WorksheetNotFound(_) => "WORKSHEET_NOT_FOUND",
            AppError::WorksheetReadOnly(_) => "WORKSHEET_READ_ONLY",
            AppError::WriteScopeRequired => "WRITE_SCOPE_REQUIRED",
            AppError::RowConflict(_) => "ROW_CONFLICT",
            AppError::GoogleApiError(_) => "GOOGLE_API_ERROR",
            AppError::NetworkError(_) => "NETWORK_ERROR",
            AppError::UnexpectedStructure(_) => "UNEXPECTED_STRUCTURE",
            AppError::InvalidInput(_) => "INVALID_INPUT",
            AppError::StorageError(_) => "STORAGE_ERROR",
            AppError::KeychainError(_) => "KEYCHAIN_ERROR",
        }
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            AppError::InvalidSpreadsheetUrl(_)
            | AppError::InvalidSpreadsheetId(_)
            | AppError::OAuthStateMismatch
            | AppError::InvalidInput(_) => StatusCode::BAD_REQUEST,
            AppError::NotAuthenticated | AppError::TokenRefreshFailed(_) => {
                StatusCode::UNAUTHORIZED
            }
            AppError::GooglePermissionDenied
            | AppError::WorksheetReadOnly(_)
            | AppError::WriteScopeRequired => StatusCode::FORBIDDEN,
            AppError::RowConflict(_) => StatusCode::CONFLICT,
            AppError::SpreadsheetNotFound | AppError::WorksheetNotFound(_) => StatusCode::NOT_FOUND,
            AppError::SpreadsheetNotConfigured => StatusCode::PRECONDITION_REQUIRED,
            AppError::GoogleRateLimited => StatusCode::TOO_MANY_REQUESTS,
            AppError::OAuthNotConfigured(_)
            | AppError::OAuthExchangeFailed(_)
            | AppError::GoogleApiError(_)
            | AppError::NetworkError(_) => StatusCode::BAD_GATEWAY,
            AppError::UnexpectedStructure(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AppError::StorageError(_) | AppError::KeychainError(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let code = self.code();
        let message = self.to_string();

        // Log server-side diagnostic without ever logging tokens or secrets.
        error!(code = code, status = %status, detail = %message, "API request error");

        (
            status,
            Json(ErrorBody {
                error: message,
                code,
            }),
        )
            .into_response()
    }
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        AppError::StorageError(err.to_string())
    }
}
