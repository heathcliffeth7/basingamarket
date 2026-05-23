use axum::{
    extract::{Path, State},
    http::{HeaderMap, HeaderName},
    Json,
};
use basingamarket_auth::{normalize_solana_pubkey, AuthError, PrivyLinkedAccount};
use basingamarket_db::ProfileRow;
use serde::{Deserialize, Serialize};

use crate::{
    privy_users::PrivyUserLookupError, require_privy_session,
    wallet_sessions::require_wallet_owner, ApiError, AppState,
};

const IDENTITY_TOKEN_HEADER: HeaderName = HeaderName::from_static("x-bm-identity-token");

#[derive(Debug, Deserialize)]
pub(crate) struct UpdateProfileRequest {
    #[serde(default)]
    username: Option<Option<String>>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProfileResponse {
    wallet_address: String,
    username: Option<String>,
    x_username: Option<String>,
    x_profile_url: Option<String>,
    x_display_name: Option<String>,
    x_avatar_url: Option<String>,
    display_name: Option<String>,
    avatar_url: Option<String>,
}

#[derive(Debug)]
struct VerifiedXAccount {
    subject: String,
    username: String,
    display_name: Option<String>,
    avatar_url: Option<String>,
}

pub(crate) async fn get_profile(
    State(state): State<AppState>,
    Path(identifier): Path<String>,
) -> Result<Json<ProfileResponse>, ApiError> {
    Ok(Json(resolve_profile_identifier(&state, &identifier).await?))
}

pub(crate) async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(address): Path<String>,
    Json(payload): Json<UpdateProfileRequest>,
) -> Result<Json<ProfileResponse>, ApiError> {
    let wallet_address = normalize_solana_pubkey(&address)
        .map_err(|_| ApiError::bad_request("invalid_address", "Wallet address gecersiz."))?;
    require_wallet_owner(&state, &headers, &wallet_address).await?;
    let username = match payload.username {
        Some(username) => Some(normalize_optional_profile_username(username.as_deref())?),
        None => None,
    };
    let profile = state
        .store
        .update_profile_metadata(&wallet_address, username)
        .await
        .map_err(|_| ApiError::conflict("username_taken", "Username kullaniliyor."))?;
    state.persist_profile_metadata(profile.clone()).await?;

    Ok(Json(ProfileResponse::from(profile)))
}

pub(crate) async fn sync_x_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(address): Path<String>,
) -> Result<Json<ProfileResponse>, ApiError> {
    let wallet_address = normalize_solana_pubkey(&address)
        .map_err(|_| ApiError::bad_request("invalid_address", "Wallet address gecersiz."))?;
    require_wallet_owner(&state, &headers, &wallet_address).await?;
    let linked_accounts = verified_linked_accounts_for_request(&state, &headers).await?;
    let x_account = find_verified_x_account(&linked_accounts)?;
    let profile = state
        .store
        .sync_profile_x_account(
            &wallet_address,
            x_account.subject,
            x_account.username,
            x_account.display_name,
            x_account.avatar_url,
        )
        .await;
    state.persist_profile_metadata(profile.clone()).await?;

    Ok(Json(ProfileResponse::from(profile)))
}

async fn resolve_profile_identifier(
    state: &AppState,
    identifier: &str,
) -> Result<ProfileResponse, ApiError> {
    if let Ok(wallet_address) = normalize_solana_pubkey(identifier) {
        let profile = state.store.get_profile(&wallet_address).await;
        return Ok(ProfileResponse::from_wallet(wallet_address, profile));
    }

    let username = normalize_profile_username(identifier).ok_or_else(invalid_profile_identifier)?;
    let profile = state
        .store
        .get_profile_by_username(&username)
        .await
        .ok_or_else(|| ApiError::not_found("profile_not_found", "Profil bulunamadi."))?;
    Ok(ProfileResponse::from(profile))
}

fn normalize_optional_profile_username(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    match normalize_profile_username(value) {
        Some(username) => Ok(Some(username)),
        None if username_is_blank(value) => Ok(None),
        None => Err(ApiError::bad_request(
            "invalid_username",
            "Username gecersiz.",
        )),
    }
}

fn normalize_profile_username(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value.strip_prefix('@').unwrap_or(value);
    let username = value.to_ascii_lowercase();
    if !valid_profile_username(&username) {
        return None;
    }
    Some(username)
}

fn username_is_blank(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || value == "@"
}

fn valid_profile_username(username: &str) -> bool {
    if !(3..=20).contains(&username.len()) {
        return false;
    }
    let mut chars = username.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_')
}

fn invalid_profile_identifier() -> ApiError {
    ApiError::bad_request("invalid_profile_identifier", "Profile identifier gecersiz.")
}

async fn verified_linked_accounts_for_request(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Vec<PrivyLinkedAccount>, ApiError> {
    let claims = require_privy_session(state, headers)?;
    if let Some(identity_token) = identity_token_header(headers) {
        let auth = state
            .auth
            .as_ref()
            .ok_or_else(ApiError::auth_not_configured)?;
        let identity_claims = auth
            .verify_identity_token(identity_token)
            .map_err(auth_error_to_api)?;
        if identity_claims.user_id != claims.user_id {
            return Err(ApiError::forbidden(
                "identity_token_user_mismatch",
                "Identity token kullanici eslesmedi.",
            ));
        }
        return Ok(identity_claims.linked_accounts);
    }

    let Some(privy_users) = &state.privy_users else {
        return Err(ApiError::service_unavailable(
            "x_account_lookup_unavailable",
            "X account lookup is temporarily unavailable.",
        ));
    };
    privy_users
        .linked_accounts_for_user(&claims.user_id)
        .await
        .map_err(x_account_lookup_error)
}

fn identity_token_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(&IDENTITY_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn auth_error_to_api(error: AuthError) -> ApiError {
    match error {
        AuthError::MissingAuthConfig | AuthError::InvalidVerificationKey => {
            ApiError::auth_not_configured()
        }
        _ => ApiError::unauthorized(),
    }
}

fn x_account_lookup_error(error: PrivyUserLookupError) -> ApiError {
    if error.is_not_found() {
        return ApiError::bad_request("x_account_not_linked", "X hesabi bagli degil.");
    }
    if error.is_config_error() {
        return ApiError::service_unavailable(
            "x_account_lookup_unavailable",
            "X account lookup is temporarily unavailable.",
        );
    }
    match error {
        PrivyUserLookupError::InvalidLinkedAccounts(AuthError::InvalidToken)
        | PrivyUserLookupError::UserMismatch => {
            ApiError::bad_request("x_account_not_linked", "X hesabi bagli degil.")
        }
        PrivyUserLookupError::InvalidLinkedAccounts(
            AuthError::MissingAuthConfig | AuthError::InvalidVerificationKey,
        ) => ApiError::service_unavailable(
            "x_account_lookup_unavailable",
            "X account lookup is temporarily unavailable.",
        ),
        PrivyUserLookupError::InvalidLinkedAccounts(error) => {
            tracing::warn!(
                ?error,
                "privy linked accounts could not be parsed for X sync"
            );
            ApiError::bad_request("x_account_not_linked", "X hesabi bagli degil.")
        }
        PrivyUserLookupError::Request(error) => {
            tracing::warn!(error = %error, "privy user lookup request failed for X sync");
            ApiError::service_unavailable(
                "x_account_lookup_failed",
                "X account lookup is temporarily unavailable.",
            )
        }
        PrivyUserLookupError::Status(status) => {
            tracing::warn!(%status, "privy user lookup returned an error status for X sync");
            ApiError::service_unavailable(
                "x_account_lookup_failed",
                "X account lookup is temporarily unavailable.",
            )
        }
        PrivyUserLookupError::MissingConfig | PrivyUserLookupError::InvalidBaseUrl => {
            ApiError::service_unavailable(
                "x_account_lookup_unavailable",
                "X account lookup is temporarily unavailable.",
            )
        }
    }
}

fn find_verified_x_account(accounts: &[PrivyLinkedAccount]) -> Result<VerifiedXAccount, ApiError> {
    accounts
        .iter()
        .filter(|account| account.account_type == "twitter_oauth")
        .find_map(|account| {
            let subject = non_empty(account.subject.as_deref())?.to_owned();
            let username = normalize_x_username(non_empty(account.username.as_deref())?)?;
            Some(VerifiedXAccount {
                subject,
                username,
                display_name: non_empty(account.name.as_deref()).map(str::to_owned),
                avatar_url: non_empty(account.profile_picture_url.as_deref()).map(str::to_owned),
            })
        })
        .ok_or_else(|| ApiError::bad_request("x_account_not_linked", "X hesabi bagli degil."))
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn normalize_x_username(value: &str) -> Option<String> {
    let username = value.trim().trim_start_matches('@').to_ascii_lowercase();
    if valid_x_username(&username) {
        Some(username)
    } else {
        None
    }
}

fn valid_x_username(username: &str) -> bool {
    (1..=15).contains(&username.len())
        && username
            .chars()
            .all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_')
}

fn public_x_profile_url(username: &str) -> String {
    format!("https://x.com/{username}")
}

impl ProfileResponse {
    fn from_wallet(wallet_address: String, profile: Option<ProfileRow>) -> Self {
        match profile {
            Some(profile) => Self::from(profile),
            None => Self {
                wallet_address,
                username: None,
                x_username: None,
                x_profile_url: None,
                x_display_name: None,
                x_avatar_url: None,
                display_name: None,
                avatar_url: None,
            },
        }
    }
}

impl From<ProfileRow> for ProfileResponse {
    fn from(profile: ProfileRow) -> Self {
        let verified_x_username = profile
            .x_subject
            .as_deref()
            .filter(|subject| !subject.trim().is_empty())
            .and(profile.x_username)
            .filter(|username| valid_x_username(username));
        let (x_profile_url, x_display_name, x_avatar_url) =
            if let Some(username) = verified_x_username.as_deref() {
                (
                    Some(public_x_profile_url(username)),
                    profile.x_display_name,
                    profile.x_avatar_url,
                )
            } else {
                (None, None, None)
            };
        Self {
            wallet_address: profile.wallet_address,
            username: profile.username,
            x_username: verified_x_username,
            x_profile_url,
            x_display_name,
            x_avatar_url,
            display_name: profile.display_name,
            avatar_url: profile.avatar_url,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        find_verified_x_account, normalize_optional_profile_username, normalize_profile_username,
        ProfileResponse,
    };
    use basingamarket_auth::PrivyLinkedAccount;
    use basingamarket_db::ProfileRow;
    use chrono::Utc;

    #[test]
    fn profile_username_normalization_accepts_at_prefix_and_lowercases() {
        assert_eq!(
            normalize_profile_username(" @Signal_Runner ").as_deref(),
            Some("signal_runner")
        );
    }

    #[test]
    fn optional_profile_username_can_clear_blank_values() {
        assert_eq!(normalize_optional_profile_username(Some("")).unwrap(), None);
        assert_eq!(
            normalize_optional_profile_username(Some("@")).unwrap(),
            None
        );
        assert_eq!(normalize_optional_profile_username(None).unwrap(), None);
    }

    #[test]
    fn verified_x_account_parser_reads_privy_twitter_fields() {
        let account = find_verified_x_account(&[PrivyLinkedAccount {
            account_type: "twitter_oauth".to_owned(),
            address: None,
            chain_type: None,
            subject: Some("twitter-subject".to_owned()),
            username: Some("@Signal_Runner".to_owned()),
            name: Some("Signal Runner".to_owned()),
            profile_picture_url: Some("https://pbs.twimg.com/profile.jpg".to_owned()),
        }])
        .unwrap();

        assert_eq!(account.subject, "twitter-subject");
        assert_eq!(account.username, "signal_runner");
        assert_eq!(account.display_name.as_deref(), Some("Signal Runner"));
        assert_eq!(
            account.avatar_url.as_deref(),
            Some("https://pbs.twimg.com/profile.jpg")
        );
    }

    #[test]
    fn legacy_manual_x_url_is_not_public_without_verified_subject() {
        let response = ProfileResponse::from(ProfileRow {
            wallet_address: "wallet".to_owned(),
            username: None,
            x_subject: None,
            x_username: Some("signal_runner".to_owned()),
            x_display_name: Some("Signal Runner".to_owned()),
            x_avatar_url: Some("https://pbs.twimg.com/profile.jpg".to_owned()),
            x_verified_at: None,
            display_name: None,
            avatar_url: None,
            updated_at: Utc::now(),
        });

        assert_eq!(response.x_username, None);
        assert_eq!(response.x_profile_url, None);
    }
}
