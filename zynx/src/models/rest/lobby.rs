// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use serde::{Deserialize, Serialize};

use crate::models::payloads::{
    APILobby, APILobbyInvite, APILobbyMember, APILobbyMessage, LobbyMemberFlags, MessageFlags,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RESTAPILobbyMember {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::utils::serde::flags_numeric_opt"
    )]
    pub flags: Option<LobbyMemberFlags>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_name: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RESTPostAPILobbyJSONBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<RESTAPILobbyMember>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_timeout_seconds: Option<u64>,
}

pub type RESTPostAPILobbyResult = APILobby;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RESTPutAPILobbyJSONBody {
    pub secret: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_timeout_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobby_metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_metadata: Option<Option<std::collections::HashMap<String, String>>>,
}

pub type RESTPutAPILobbyResult = APILobby;
pub type RESTGetAPILobbyResult = APILobby;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RESTPatchAPILobbyJSONBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<RESTAPILobbyMember>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_timeout_seconds: Option<u64>,
}

pub type RESTPatchAPILobbyResult = APILobby;
pub type RESTDeleteAPILobbyResult = ();
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RESTPutAPILobbyMemberJSONBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::utils::serde::flags_numeric_opt"
    )]
    pub flags: Option<LobbyMemberFlags>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_name: Option<Option<String>>,
}
pub type RESTPutAPILobbyMemberResult = APILobbyMember;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RESTAPIBulkUpdateLobbyMember {
    #[serde(flatten)]
    pub member: RESTAPILobbyMember,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove_member: Option<bool>,
}

pub type RESTPostAPILobbyMembersBulkUpdateJSONBody = Vec<RESTAPIBulkUpdateLobbyMember>;
pub type RESTPostAPILobbyMembersBulkUpdateResult = Vec<APILobbyMember>;
pub type RESTDeleteAPILobbyMemberResult = ();
pub type RESTDeleteAPICurrentLobbyMemberResult = ();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RESTPatchAPILobbyChannelLinkingJSONBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
}

pub type RESTPatchAPILobbyChannelLinkingResult = APILobby;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RESTPostAPILobbyMessageJSONBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::utils::serde::flags_numeric_opt"
    )]
    pub flags: Option<MessageFlags>,
}

pub type RESTPostAPILobbyMessageResult = APILobbyMessage;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RESTGetAPILobbyMessagesQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

pub type RESTGetAPILobbyMessagesResult = Vec<APILobbyMessage>;
pub type RESTPutAPILobbyMessageModerationMetadataJSONBody =
    std::collections::HashMap<String, String>;
pub type RESTPutAPILobbyMessageModerationMetadataResult = ();
pub type RESTPostAPICurrentLobbyMemberInviteResult = APILobbyInvite;
pub type RESTPostAPILobbyMemberInviteResult = APILobbyInvite;
