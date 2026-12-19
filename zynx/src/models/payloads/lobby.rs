// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

use super::channel::{APIChannel, MessageFlags, MessageType};
use super::user::APIUser;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APILobby {
    pub id: String,
    pub application_id: String,
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    pub members: Vec<APILobbyMember>,
    pub linked_channel: Option<APIChannel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APILobbyMember {
    pub id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::utils::serde::present_nullable"
    )]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(default, with = "crate::utils::serde::flags_numeric_opt")]
    pub flags: Option<LobbyMemberFlags>,
    pub additional_name: Option<String>,
}

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
    #[serde(transparent)]
    pub struct LobbyMemberFlags: u32 {
        const CanLinkLobby = 1 << 0;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APILobbyMessage {
    pub id: String,
    pub r#type: MessageType,
    pub content: String,
    pub lobby_id: String,
    pub channel_id: String,
    pub author: APIUser,
    pub lobby_member: Option<APILobbyMessageLobbyMember>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::utils::serde::present_nullable"
    )]
    pub metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::utils::serde::present_nullable"
    )]
    pub moderation_metadata: Option<Option<std::collections::HashMap<String, String>>>,
    #[serde(with = "crate::utils::serde::flags_numeric")]
    pub flags: MessageFlags,
    pub application_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct APILobbyMessageLobbyMember {
    pub additional_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct APILobbyInvite {
    pub code: String,
}
