// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use crate::models::payloads::APIInvite;
use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};

/// See <https://discord.com/developers/docs/resources/invite#get-invite>
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RESTGetAPIInviteQuery {
    /// Whether the invite should contain approximate member counts
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_counts: Option<bool>,
    /// Whether the invite should contain the expiration date
    ///
    /// **Deprecated:** The expiration date is always returned, regardless of this query parameter.
    /// See <https://github.com/discord/discord-api-docs/pull/7424>
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_expiration: Option<bool>,
    /// The guild scheduled event to include with the invite
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guild_scheduled_event_id: Option<String>,
}

pub type RESTGetAPIInviteResult = APIInvite;

/// See <https://discord.com/developers/docs/resources/invite#delete-invite>
pub type RESTDeleteAPIInviteResult = APIInvite;

pub type RESTGetAPIInviteTargetUsersResult = Vec<u8>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RESTPutAPIInviteTargetUsersFormDataBody {
    pub target_users_file: serde_json::Value,
}

pub type RESTPutAPIInviteTargetUsersResult = ();
pub type RESTPutAPIInviteTargetUserResult = ();
pub type RESTDeleteAPIInviteTargetUserResult = ();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RESTPostAPIInviteTargetUsersBulkAddJSONBody {
    pub user_ids: Vec<String>,
}

pub type RESTPostAPIInviteTargetUsersBulkAddResult = ();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RESTPostAPIInviteTargetUsersBulkDeleteJSONBody {
    pub user_ids: Vec<String>,
}

pub type RESTPostAPIInviteTargetUsersBulkDeleteResult = ();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RESTGetAPIInviteTargetUsersJobStatusResult {
    pub status: InviteTargetUsersJobStatus,
    pub total_users: u64,
    pub processed_users: u64,
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub created_at: Option<Option<String>>,
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub completed_at: Option<Option<String>>,
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub error_message: Option<Option<String>>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum InviteTargetUsersJobStatus {
    Unspecified = 0,
    Processing = 1,
    Completed = 2,
    Failed = 3,
}
