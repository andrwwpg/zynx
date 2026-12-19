// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};

/// External account identity associated with a Discord user and application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct APIApplicationIdentity {
    pub user_id: String,
    pub provider_type: String,
    pub provider_id: Option<String>,
    pub provider_issued_user_id: String,
}

#[deprecated(note = "Use APIApplicationIdentity instead")]
pub type APIUserApplicationIdentity = APIApplicationIdentity;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIApplicationIdentityProfile {
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub username: Option<Option<String>>,
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub metadata: Option<Option<serde_json::Map<String, serde_json::Value>>>,
    #[serde(deserialize_with = "crate::utils::serde::present_nullable")]
    pub data: Option<Option<APIApplicationIdentityProfileData>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct APIApplicationIdentityProfileData {
    pub primary: Option<APIApplicationIdentityProfilePrimaryData>,
    pub dynamic: Option<Vec<APIApplicationIdentityProfileDynamicField>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct APIApplicationIdentityProfilePrimaryData {
    pub season: Option<String>,
    pub rank_name: Option<String>,
    pub rank_image: Option<APIApplicationIdentityProfileMedia>,
    pub highest_rank: Option<String>,
    pub highest_rank_image: Option<APIApplicationIdentityProfileMedia>,
    pub featured_played_character: Option<String>,
    pub featured_played_character_image: Option<APIApplicationIdentityProfileMedia>,
    pub playtime_hours: Option<f64>,
    pub total_wins: Option<f64>,
    pub current_period_wins: Option<f64>,
    pub total_games: Option<f64>,
    pub current_period_games: Option<f64>,
    pub total_kills: Option<f64>,
    pub current_period_kills: Option<f64>,
    pub total_assists: Option<f64>,
    pub current_period_assists: Option<f64>,
    pub total_deaths: Option<f64>,
    pub current_period_deaths: Option<f64>,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum ApplicationIdentityProfileDynamicFieldType {
    String = 1,
    Number = 2,
    Media = 3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIBaseApplicationIdentityProfileDynamicField<Type, Value> {
    #[serde(rename = "type")]
    pub r#type: Type,
    pub name: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIApplicationIdentityProfileStringDynamicField {
    #[serde(rename = "type")]
    pub r#type: ApplicationIdentityProfileDynamicFieldType,
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIApplicationIdentityProfileNumberDynamicField {
    #[serde(rename = "type")]
    pub r#type: ApplicationIdentityProfileDynamicFieldType,
    pub name: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIApplicationIdentityProfileMediaDynamicField {
    #[serde(rename = "type")]
    pub r#type: ApplicationIdentityProfileDynamicFieldType,
    pub name: String,
    pub value: APIApplicationIdentityProfileMedia,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum APIApplicationIdentityProfileDynamicField {
    APIApplicationIdentityProfileStringDynamicField(
        APIApplicationIdentityProfileStringDynamicField,
    ),
    APIApplicationIdentityProfileNumberDynamicField(
        APIApplicationIdentityProfileNumberDynamicField,
    ),
    APIApplicationIdentityProfileMediaDynamicField(APIApplicationIdentityProfileMediaDynamicField),
}

crate::utils::serde::numeric_union!(
    APIApplicationIdentityProfileDynamicField,
    "/type",
    {
        1 => APIApplicationIdentityProfileStringDynamicField,
        2 => APIApplicationIdentityProfileNumberDynamicField,
        3 => APIApplicationIdentityProfileMediaDynamicField,
    }
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct APIApplicationIdentityProfileMedia {
    pub url: String,
}
