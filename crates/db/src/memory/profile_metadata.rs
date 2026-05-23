use chrono::Utc;

use crate::rows::ProfileRow;

use super::InMemoryProjectionStore;

impl InMemoryProjectionStore {
    pub async fn get_profile(&self, wallet_address: &str) -> Option<ProfileRow> {
        self.state
            .read()
            .await
            .profiles
            .get(wallet_address)
            .cloned()
    }

    pub async fn get_profile_by_username(&self, username: &str) -> Option<ProfileRow> {
        self.state
            .read()
            .await
            .profiles
            .values()
            .find(|profile| profile.username.as_deref() == Some(username))
            .cloned()
    }

    pub async fn upsert_profile(&self, row: ProfileRow) {
        self.state
            .write()
            .await
            .profiles
            .insert(row.wallet_address.clone(), row);
    }

    pub async fn update_profile_metadata(
        &self,
        wallet_address: &str,
        username: Option<Option<String>>,
    ) -> Result<ProfileRow, String> {
        let mut state = self.state.write().await;
        if let Some(Some(username)) = username.as_ref() {
            if let Some(existing) = state.profiles.values().find(|profile| {
                profile.wallet_address != wallet_address
                    && profile.username.as_deref() == Some(username)
            }) {
                return Err(existing.wallet_address.clone());
            }
        }

        let now = Utc::now();
        let profile = state
            .profiles
            .entry(wallet_address.to_owned())
            .or_insert_with(|| ProfileRow {
                wallet_address: wallet_address.to_owned(),
                username: None,
                x_subject: None,
                x_username: None,
                x_display_name: None,
                x_avatar_url: None,
                x_verified_at: None,
                display_name: None,
                avatar_url: None,
                updated_at: now,
            });
        if let Some(username) = username {
            profile.username = username;
        }
        profile.updated_at = now;
        Ok(profile.clone())
    }

    pub async fn sync_profile_x_account(
        &self,
        wallet_address: &str,
        x_subject: String,
        x_username: String,
        x_display_name: Option<String>,
        x_avatar_url: Option<String>,
    ) -> ProfileRow {
        let mut state = self.state.write().await;
        let now = Utc::now();
        let profile = state
            .profiles
            .entry(wallet_address.to_owned())
            .or_insert_with(|| ProfileRow {
                wallet_address: wallet_address.to_owned(),
                username: None,
                x_subject: None,
                x_username: None,
                x_display_name: None,
                x_avatar_url: None,
                x_verified_at: None,
                display_name: None,
                avatar_url: None,
                updated_at: now,
            });
        profile.x_subject = Some(x_subject);
        profile.x_username = Some(x_username);
        profile.x_display_name = x_display_name;
        profile.x_avatar_url = x_avatar_url;
        profile.x_verified_at = Some(now);
        profile.updated_at = now;
        profile.clone()
    }
}
