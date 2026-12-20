// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use serde::{Deserialize, Serialize};

use crate::models::payloads::{
    APIApplicationIdentity, APIApplicationIdentityProfile, APIApplicationIdentityProfileData,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RESTPatchAPIApplicationIdentityProfileJSONBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<APIApplicationIdentityProfileData>,
}

pub type RESTPatchAPIApplicationIdentityProfileResult = Option<APIApplicationIdentityProfile>;
pub type RESTGetAPIApplicationIdentityProfileResult = APIApplicationIdentityProfile;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RESTGetAPIUserApplicationIdentitiesResult {
    pub identities: Vec<APIApplicationIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RESTGetAPIApplicationIdentitiesQuery {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RESTGetAPIApplicationIdentitiesResult {
    pub identities: Vec<APIApplicationIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RESTPostAPIApplicationIdentityDeleteJSONBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}

pub type RESTPostAPIApplicationIdentityDeleteResult = ();
