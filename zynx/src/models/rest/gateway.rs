// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use crate::models::payloads::{APIGatewayBotInfo, APIGatewayInfo};
use serde::{Deserialize, Serialize};

/// Query parameters supported by Discord Gateway URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayURLQuery {
    pub v: String,
    pub encoding: GatewayEncoding,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compress: Option<GatewayCompression>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GatewayEncoding {
    #[serde(rename = "etf")]
    Etf,
    #[serde(rename = "json")]
    Json,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GatewayCompression {
    #[serde(rename = "zlib-stream")]
    ZlibStream,
    #[serde(rename = "zstd-stream")]
    ZstdStream,
}

/// See <https://discord.com/developers/docs/topics/gateway#get-gateway>
pub type RESTGetAPIGatewayResult = APIGatewayInfo;

/// See <https://discord.com/developers/docs/topics/gateway#get-gateway-bot>
pub type RESTGetAPIGatewayBotResult = APIGatewayBotInfo;
