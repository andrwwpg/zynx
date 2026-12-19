//! An optional Lavalink v4 client for searching and controlling audio players.
use crate::models::{
    gateway::GatewayVoiceServerUpdateDispatchData, payloads::voice::APIVoiceState,
};
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client as HttpClient, Method, Url, header::AUTHORIZATION as HTTP_AUTHORIZATION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    net::TcpStream,
    sync::{Mutex, RwLock, mpsc, watch},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::header::{
            AUTHORIZATION as WS_AUTHORIZATION, HeaderName, HeaderValue as WsHeaderValue,
        },
    },
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const EVENT_CAPACITY: usize = 256;
const DEFAULT_RESUME_TIMEOUT: u64 = 60;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Settings for one Lavalink node.
pub struct LavalinkConfig {
    address: String,
    password: String,
    bot_user_id: String,
    client_name: String,
}

impl LavalinkConfig {
    /// Create a connection for a Lavalink URL, server password and Discord bot ID.
    pub fn new(
        address: impl Into<String>,
        password: impl Into<String>,
        bot_user_id: impl Into<String>,
    ) -> Self {
        Self {
            address: address.into(),
            password: password.into(),
            bot_user_id: bot_user_id.into(),
            client_name: format!("zynx/{}", env!("CARGO_PKG_VERSION")),
        }
    }

    /// Set the Lavalink `Client-Name` handshake header.
    pub fn client_name(mut self, name: impl Into<String>) -> Self {
        self.client_name = name.into();
        self
    }
}

#[derive(Clone)]
struct Node {
    http: HttpClient,
    base_url: Url,
    websocket_url: Url,
    password: String,
    bot_user_id: String,
    client_name: String,
    session_id: Arc<RwLock<String>>,
}

/// A connected Lavalink node. It reconnects and resumes its session automatically.
pub struct LavalinkClient {
    node: Arc<Node>,
    events: Mutex<mpsc::Receiver<LavalinkEvent>>,
    pending_voice: Mutex<HashMap<String, PendingVoice>>,
    voice_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    websocket_task: Option<JoinHandle<()>>,
    shutdown: watch::Sender<bool>,
}

#[derive(Default)]
struct PendingVoice {
    state: Option<DiscordVoiceState>,
    server: Option<(String, String)>,
    applied: Option<VoiceCredentials>,
}

#[derive(Debug, Clone)]
struct DiscordVoiceState {
    session_id: String,
    channel_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VoiceCredentials {
    session_id: String,
    channel_id: Option<String>,
    endpoint: String,
    token: String,
}

impl LavalinkClient {
    /// Connect to Lavalink, authenticate and enable session resuming.
    pub async fn connect(config: LavalinkConfig) -> Result<Self> {
        ensure!(
            !config.password.is_empty(),
            "Lavalink password cannot be empty"
        );
        ensure!(
            !config.bot_user_id.is_empty()
                && config.bot_user_id.bytes().all(|b| b.is_ascii_digit()),
            "bot user ID must contain only digits"
        );
        ensure!(
            !config.client_name.is_empty(),
            "client name cannot be empty"
        );

        let mut base_url = Url::parse(&config.address).context("invalid Lavalink address")?;
        ensure!(
            matches!(base_url.scheme(), "http" | "https"),
            "Lavalink address must start with http:// or https://"
        );
        ensure!(
            base_url.username().is_empty()
                && base_url.password().is_none()
                && base_url.query().is_none()
                && base_url.fragment().is_none()
                && base_url.path() == "/",
            "Lavalink address must be a server URL without credentials, path, query or fragment"
        );
        let mut websocket_url = base_url.clone();
        websocket_url
            .set_scheme(if base_url.scheme() == "https" {
                "wss"
            } else {
                "ws"
            })
            .map_err(|_| anyhow::anyhow!("could not create Lavalink WebSocket URL"))?;
        websocket_url.set_path("/v4/websocket");

        base_url.set_path("/");
        let http = HttpClient::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(CONNECT_TIMEOUT)
            .build()
            .context("could not create Lavalink HTTP client")?;
        let node = Arc::new(Node {
            http,
            base_url,
            websocket_url,
            password: config.password,
            bot_user_id: config.bot_user_id,
            client_name: config.client_name,
            session_id: Arc::new(RwLock::new(String::new())),
        });

        let (socket, ready, queued) = connect_socket(&node, None).await?;
        *node.session_id.write().await = ready.session_id.clone();
        set_resuming(&node, &ready.session_id).await?;

        let (sender, receiver) = mpsc::channel(EVENT_CAPACITY);
        let (shutdown, shutdown_rx) = watch::channel(false);
        let websocket_task = tokio::spawn(reconnect(
            node.clone(),
            socket,
            ready.session_id,
            ready.resumed,
            queued,
            sender,
            shutdown_rx,
        ));
        Ok(Self {
            node,
            events: Mutex::new(receiver),
            pending_voice: Mutex::new(HashMap::new()),
            voice_locks: Mutex::new(HashMap::new()),
            websocket_task: Some(websocket_task),
            shutdown,
        })
    }

    /// Wait for the next Lavalink event.
    pub async fn next_event(&self) -> Result<LavalinkEvent> {
        self.events
            .lock()
            .await
            .recv()
            .await
            .context("Lavalink event stream closed")
    }

    /// The current Lavalink session ID, used for REST player requests.
    pub async fn session_id(&self) -> String {
        self.node.session_id.read().await.clone()
    }

    /// Search a source with an identifier such as `ytsearch: song name`.
    pub async fn load_tracks(&self, identifier: &str) -> Result<TrackLoadResult> {
        let url = self.node.url("loadtracks")?;
        let response = self
            .node
            .http
            .get(url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .query(&[("identifier", identifier)])
            .send()
            .await
            .context("could not search Lavalink")?;
        let value = response_json(response).await?;
        TrackLoadResult::from_value(value)
    }

    /// Decode an encoded track without loading it into a player.
    pub async fn decode_track(&self, encoded: &str) -> Result<Track> {
        let url = self.node.url("decodetrack")?;
        let response = self
            .node
            .http
            .get(url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .query(&[("encodedTrack", encoded)])
            .send()
            .await
            .context("could not decode Lavalink track")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink decoded track response")
    }

    /// Decode multiple encoded tracks in one request.
    pub async fn decode_tracks(&self, encoded: &[String]) -> Result<Vec<Track>> {
        let url = self.node.url("decodetracks")?;
        let response = self
            .node
            .http
            .post(url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .json(encoded)
            .send()
            .await
            .context("could not decode Lavalink tracks")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink decoded tracks response")
    }

    /// Return server details, enabled source managers, filters and plugins.
    pub async fn info(&self) -> Result<LavalinkInfo> {
        let response = self
            .node
            .http
            .get(self.node.url("info")?)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not get Lavalink info")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink info response")
    }

    /// Return the Lavalink server version string.
    pub async fn version(&self) -> Result<String> {
        let response = self
            .node
            .http
            .get(
                self.node
                    .base_url
                    .join("/version")
                    .context("invalid Lavalink version URL")?,
            )
            .send()
            .await
            .context("could not get Lavalink version")?;
        let status = response.status();
        let version = response
            .text()
            .await
            .context("could not read Lavalink version response")?;
        ensure!(
            status.is_success(),
            "Lavalink returned HTTP {status}: {version}"
        );
        Ok(version)
    }

    /// Return current server statistics.
    pub async fn stats(&self) -> Result<LavalinkStats> {
        let response = self
            .node
            .http
            .get(self.node.url("stats")?)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not get Lavalink stats")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink stats response")
    }

    /// Return route-planner status, or `None` when no planner is configured.
    pub async fn route_planner_status(&self) -> Result<Option<RoutePlannerStatus>> {
        let response = self
            .node
            .http
            .get(self.node.url("routeplanner/status")?)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not get Lavalink route planner status")?;
        if response.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        serde_json::from_value(response_json(response).await?)
            .map(Some)
            .context("invalid Lavalink route planner status response")
    }

    /// Unmark one failed address in the configured route planner's IP block.
    pub async fn free_failed_address(&self, address: &str) -> Result<()> {
        ensure!(!address.is_empty(), "route planner address cannot be empty");
        let response = self
            .node
            .http
            .post(self.node.url("routeplanner/free/address")?)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .json(&serde_json::json!({"address": address}))
            .send()
            .await
            .context("could not free Lavalink route planner address")?;
        check_response(response).await
    }

    /// Unmark all failed addresses in the configured route planner.
    pub async fn free_all_failed_addresses(&self) -> Result<()> {
        let response = self
            .node
            .http
            .post(self.node.url("routeplanner/free/all")?)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not free Lavalink route planner addresses")?;
        check_response(response).await
    }

    /// Return all active players in this Lavalink session.
    pub async fn players(&self) -> Result<Vec<Player>> {
        let session = self.session_id().await;
        validate_id(&session, "Lavalink session ID")?;
        let url = self.node.url(&format!("sessions/{session}/players"))?;
        let response = self
            .node
            .http
            .get(url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not get Lavalink players")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink players response")
    }

    /// Return the player for a guild, or an error if no player exists.
    pub async fn player(&self, guild_id: &str) -> Result<Player> {
        validate_id(guild_id, "guild ID")?;
        let session = self.session_id().await;
        validate_id(&session, "Lavalink session ID")?;
        let url = self
            .node
            .url(&format!("sessions/{session}/players/{guild_id}"))?;
        let response = self
            .node
            .http
            .get(url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not get Lavalink player")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink player response")
    }

    /// Update session resuming and its timeout in seconds.
    pub async fn update_session(
        &self,
        resuming: bool,
        timeout_seconds: u64,
    ) -> Result<SessionConfig> {
        update_session(
            &self.node,
            &self.session_id().await,
            resuming,
            timeout_seconds,
        )
        .await
    }

    /// Load a track into a guild's player.
    pub async fn play(&self, guild_id: &str, track: &Track) -> Result<Player> {
        self.update_player(
            guild_id,
            PlayerUpdate {
                track: Some(Some(TrackUpdate::new(track.encoded.clone()))),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Play a track only when the player is not already playing one.
    pub async fn play_if_idle(&self, guild_id: &str, track: &Track) -> Result<Player> {
        self.patch_player(
            guild_id,
            PlayerUpdate {
                track: Some(Some(TrackUpdate::new(track.encoded.clone()))),
                ..PlayerUpdate::default()
            },
            true,
        )
        .await
    }

    /// Stop the current track.
    pub async fn stop(&self, guild_id: &str) -> Result<Player> {
        self.update_player(
            guild_id,
            PlayerUpdate {
                track: Some(None),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Pause or resume playback.
    pub async fn set_paused(&self, guild_id: &str, paused: bool) -> Result<Player> {
        self.update_player(
            guild_id,
            PlayerUpdate {
                paused: Some(paused),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Seek to a position in milliseconds.
    pub async fn seek(&self, guild_id: &str, position_ms: u64) -> Result<Player> {
        self.update_player(
            guild_id,
            PlayerUpdate {
                position: Some(position_ms),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Set when the current track should stop, in milliseconds from the start.
    pub async fn set_end_time(&self, guild_id: &str, end_time_ms: Option<u64>) -> Result<Player> {
        self.update_player(
            guild_id,
            PlayerUpdate {
                end_time: Some(end_time_ms),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Set player volume from 0 (silent) to 1,000 (maximum).
    pub async fn set_volume(&self, guild_id: &str, volume: u16) -> Result<Player> {
        ensure!(volume <= 1_000, "volume must be between 0 and 1,000");
        self.update_player(
            guild_id,
            PlayerUpdate {
                volume: Some(volume),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Replace the player's current audio filters.
    pub async fn set_filters(&self, guild_id: &str, filters: Value) -> Result<Player> {
        self.update_player(
            guild_id,
            PlayerUpdate {
                filters: Some(filters),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Send the Discord voice credentials to Lavalink after the bot joins.
    pub async fn update_voice(
        &self,
        guild_id: &str,
        session_id: &str,
        channel_id: &str,
        endpoint: &str,
        token: &str,
    ) -> Result<Player> {
        self.set_voice_state(guild_id, session_id, Some(channel_id), endpoint, token)
            .await
    }

    async fn set_voice_state(
        &self,
        guild_id: &str,
        session_id: &str,
        channel_id: Option<&str>,
        endpoint: &str,
        token: &str,
    ) -> Result<Player> {
        ensure!(!session_id.is_empty(), "voice session ID cannot be empty");
        ensure!(
            channel_id.is_none_or(|channel_id| !channel_id.is_empty()),
            "voice channel ID cannot be empty"
        );
        ensure!(!endpoint.is_empty(), "voice endpoint cannot be empty");
        ensure!(!token.is_empty(), "voice token cannot be empty");
        self.update_player(
            guild_id,
            PlayerUpdate {
                voice: Some(VoiceConnection {
                    token: token.to_owned(),
                    endpoint: endpoint.to_owned(),
                    session_id: session_id.to_owned(),
                    channel_id: channel_id.map(str::to_owned),
                }),
                ..PlayerUpdate::default()
            },
        )
        .await
    }

    /// Forward a Discord voice-state event. Returns a player once both voice
    /// Gateway events are available; updates for other users are ignored.
    pub async fn voice_state_update(&self, state: &APIVoiceState) -> Result<Option<Player>> {
        if state.base.user_id != self.node.bot_user_id {
            return Ok(None);
        }
        let Some(guild_id) = state.guild_id.as_deref() else {
            return Ok(None);
        };
        let mut pending = self.pending_voice.lock().await;
        pending.entry(guild_id.to_owned()).or_default().state = Some(DiscordVoiceState {
            session_id: state.base.session_id.clone(),
            channel_id: state.base.channel_id.clone(),
        });
        drop(pending);
        self.apply_pending_voice(guild_id).await
    }

    /// Forward a Discord voice-server event. Returns a player once both voice
    /// Gateway events are available; updates with no endpoint wait for a new one.
    pub async fn voice_server_update(
        &self,
        update: &GatewayVoiceServerUpdateDispatchData,
    ) -> Result<Option<Player>> {
        let guild_id = update.guild_id.as_str();
        let mut pending = self.pending_voice.lock().await;
        let entry = pending.entry(guild_id.to_owned()).or_default();
        if let Some(endpoint) = &update.endpoint {
            entry.server = Some((endpoint.clone(), update.token.clone()));
        } else {
            entry.server = None;
            entry.applied = None;
            return Ok(None);
        }
        drop(pending);
        self.apply_pending_voice(guild_id).await
    }

    /// Remove a guild's player from Lavalink.
    pub async fn destroy_player(&self, guild_id: &str) -> Result<()> {
        validate_id(guild_id, "guild ID")?;
        let session = self.session_id().await;
        let url = self
            .node
            .url(&format!("sessions/{session}/players/{guild_id}"))?;
        let response = self
            .node
            .http
            .delete(url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .send()
            .await
            .context("could not remove Lavalink player")?;
        check_response(response).await
    }

    /// Stop reconnecting and close the Lavalink WebSocket.
    pub async fn close(mut self) {
        let _ = self.shutdown.send(true);
        if let Some(mut task) = self.websocket_task.take()
            && timeout(Duration::from_secs(2), &mut task).await.is_err()
        {
            task.abort();
        }
    }

    /// Update any supported Lavalink player field.
    pub async fn update_player(&self, guild_id: &str, update: PlayerUpdate) -> Result<Player> {
        self.patch_player(guild_id, update, false).await
    }

    async fn patch_player(
        &self,
        guild_id: &str,
        update: PlayerUpdate,
        no_replace: bool,
    ) -> Result<Player> {
        validate_id(guild_id, "guild ID")?;
        let session = self.session_id().await;
        validate_id(&session, "Lavalink session ID")?;
        let mut url = self
            .node
            .url(&format!("sessions/{session}/players/{guild_id}"))?;
        if no_replace {
            url.query_pairs_mut().append_pair("noReplace", "true");
        }
        let response = self
            .node
            .http
            .request(Method::PATCH, url)
            .header(HTTP_AUTHORIZATION, &self.node.password)
            .json(&update)
            .send()
            .await
            .context("could not update Lavalink player")?;
        serde_json::from_value(response_json(response).await?)
            .context("invalid Lavalink player response")
    }

    async fn apply_pending_voice(&self, guild_id: &str) -> Result<Option<Player>> {
        let lock = self
            .voice_locks
            .lock()
            .await
            .entry(guild_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone();
        let _guard = lock.lock().await;

        let credentials = {
            let pending = self.pending_voice.lock().await;
            let Some(pending) = pending.get(guild_id) else {
                return Ok(None);
            };
            let (Some(state), Some((endpoint, token))) = (&pending.state, &pending.server) else {
                return Ok(None);
            };
            let credentials = VoiceCredentials {
                session_id: state.session_id.clone(),
                channel_id: state.channel_id.clone(),
                endpoint: endpoint.clone(),
                token: token.clone(),
            };
            if pending.applied.as_ref() == Some(&credentials) {
                return Ok(None);
            }
            credentials
        };

        let player = self
            .set_voice_state(
                guild_id,
                &credentials.session_id,
                credentials.channel_id.as_deref(),
                &credentials.endpoint,
                &credentials.token,
            )
            .await?;
        if let Some(pending) = self.pending_voice.lock().await.get_mut(guild_id) {
            pending.applied = Some(credentials);
        }
        Ok(Some(player))
    }
}

impl Drop for LavalinkClient {
    fn drop(&mut self) {
        if let Some(task) = self.websocket_task.take() {
            task.abort();
        }
    }
}

impl Node {
    fn url(&self, path: &str) -> Result<Url> {
        self.base_url
            .join(&format!("/v4/{path}"))
            .context("invalid Lavalink API path")
    }
}

async fn set_resuming(node: &Node, session_id: &str) -> Result<()> {
    update_session(node, session_id, true, DEFAULT_RESUME_TIMEOUT)
        .await
        .map(|_| ())
}

async fn update_session(
    node: &Node,
    session_id: &str,
    resuming: bool,
    timeout_seconds: u64,
) -> Result<SessionConfig> {
    validate_id(session_id, "Lavalink session ID")?;
    let url = node.url(&format!("sessions/{session_id}"))?;
    let response = node
        .http
        .patch(url)
        .header(HTTP_AUTHORIZATION, &node.password)
        .json(&serde_json::json!({
            "resuming": resuming,
            "timeout": timeout_seconds
        }))
        .send()
        .await
        .context("could not update Lavalink session")?;
    serde_json::from_value(response_json(response).await?)
        .context("invalid Lavalink session response")
}

async fn connect_socket(
    node: &Node,
    previous_session: Option<&str>,
) -> Result<(Socket, ReadyInfo, Vec<LavalinkEvent>)> {
    let mut request = node
        .websocket_url
        .as_str()
        .into_client_request()
        .context("invalid Lavalink WebSocket request")?;
    let headers = request.headers_mut();
    headers.insert(
        WS_AUTHORIZATION,
        WsHeaderValue::from_str(&node.password).context("invalid Lavalink password header")?,
    );
    headers.insert(
        HeaderName::from_static("user-id"),
        WsHeaderValue::from_str(&node.bot_user_id).context("invalid bot user ID header")?,
    );
    headers.insert(
        HeaderName::from_static("client-name"),
        WsHeaderValue::from_str(&node.client_name).context("invalid client name header")?,
    );
    if let Some(session_id) = previous_session {
        headers.insert(
            HeaderName::from_static("session-id"),
            WsHeaderValue::from_str(session_id).context("invalid Lavalink session ID header")?,
        );
    }

    let (mut socket, _) = timeout(
        CONNECT_TIMEOUT,
        connect_async_tls_with_config(request, None, true, Some(crate::gateway::ws::connector()?)),
    )
    .await
    .context("Lavalink WebSocket connection timed out")??;
    let (ready, queued) = timeout(CONNECT_TIMEOUT, async {
        let mut queued = Vec::new();
        loop {
            let message = socket
                .next()
                .await
                .context("Lavalink closed before sending Ready")??;
            match message {
                Message::Text(text) => {
                    let value: Value =
                        serde_json::from_str(&text).context("invalid Lavalink WebSocket event")?;
                    if value["op"] == "ready" {
                        let ready: ReadyInfo = serde_json::from_value(value)
                            .context("invalid Lavalink Ready event")?;
                        ensure!(
                            !ready.session_id.is_empty(),
                            "Lavalink sent an empty session ID"
                        );
                        return Ok((ready, queued));
                    }
                    queued.push(LavalinkEvent::from_value(value)?);
                }
                Message::Ping(data) => socket.send(Message::Pong(data)).await?,
                Message::Close(_) => bail!("Lavalink closed before sending Ready"),
                _ => {}
            }
        }
    })
    .await
    .context("timed out waiting for Lavalink Ready")??;
    Ok((socket, ready, queued))
}

async fn reconnect(
    node: Arc<Node>,
    mut socket: Socket,
    mut session_id: String,
    mut resumed: bool,
    mut queued: Vec<LavalinkEvent>,
    sender: mpsc::Sender<LavalinkEvent>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut delay = Duration::from_secs(1);
    if send_event(
        &sender,
        LavalinkEvent::Ready {
            resumed,
            session_id: session_id.clone(),
        },
    )
    .await
    .is_err()
    {
        return;
    }
    for event in queued.drain(..) {
        if send_event(&sender, event).await.is_err() {
            return;
        }
    }
    loop {
        if sender.is_closed() || *shutdown.borrow() {
            return;
        }
        if let Err(error) = read_events(&mut socket, &sender, &mut shutdown).await {
            report_connection_error(&sender, &error.to_string()).await;
        }
        if *shutdown.borrow() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(delay) => {},
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
        let connection = tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
                continue;
            }
            result = connect_socket(&node, Some(&session_id)) => result,
        };
        match connection {
            Ok((next, ready, queued)) => {
                session_id = ready.session_id.clone();
                resumed = ready.resumed;
                *node.session_id.write().await = session_id.clone();
                let resuming = tokio::select! {
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return;
                        }
                        continue;
                    }
                    result = set_resuming(&node, &session_id) => result,
                };
                if let Err(error) = resuming {
                    report_connection_error(&sender, &error.to_string()).await;
                    delay = (delay * 2).min(Duration::from_secs(30));
                } else {
                    delay = Duration::from_secs(1);
                }
                let ready_event = LavalinkEvent::Ready {
                    resumed,
                    session_id: session_id.clone(),
                };
                if send_event(&sender, ready_event).await.is_err() {
                    return;
                }
                for event in queued {
                    if send_event(&sender, event).await.is_err() {
                        return;
                    }
                }
                socket = next;
            }
            Err(error) => {
                report_connection_error(&sender, &error.to_string()).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
    }
}

async fn read_events(
    socket: &mut Socket,
    sender: &mpsc::Sender<LavalinkEvent>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<()> {
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    socket.close(None).await?;
                    return Ok(());
                }
            }
            message = socket.next() => {
                match message.context("Lavalink WebSocket ended")?.context("Lavalink WebSocket read failed")? {
                    Message::Text(text) => {
                        let value: Value =
                            serde_json::from_str(&text).context("invalid Lavalink WebSocket event")?;
                        send_event(sender, LavalinkEvent::from_value(value)?).await?;
                    }
                    Message::Ping(data) => socket.send(Message::Pong(data)).await?,
                    Message::Close(_) => bail!("Lavalink WebSocket closed"),
                    _ => {}
                }
            }
        }
    }
}

async fn report_connection_error(sender: &mpsc::Sender<LavalinkEvent>, message: &str) {
    crate::log!("WARN", "Lavalink connection lost: {message}");
    if let Err(error) = sender.try_send(LavalinkEvent::ConnectionLost(message.to_owned()))
        && !matches!(error, mpsc::error::TrySendError::Closed(_))
    {
        crate::log!(
            "WARN",
            "Lavalink event queue is full; connection error event was dropped"
        );
    }
}

async fn send_event(sender: &mpsc::Sender<LavalinkEvent>, event: LavalinkEvent) -> Result<()> {
    sender
        .send(event)
        .await
        .map_err(|error| anyhow::anyhow!("Lavalink event receiver closed: {error}"))
}

async fn response_json(response: reqwest::Response) -> Result<Value> {
    let status = response.status();
    let body = response
        .text()
        .await
        .context("could not read Lavalink response")?;
    if !status.is_success() {
        bail!("Lavalink returned HTTP {status}: {body}");
    }
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body).context("invalid Lavalink JSON response")
}

async fn check_response(response: reqwest::Response) -> Result<()> {
    let status = response.status();
    let body = response
        .text()
        .await
        .context("could not read Lavalink response")?;
    if !status.is_success() {
        bail!("Lavalink returned HTTP {status}: {body}");
    }
    Ok(())
}

fn validate_id(value: &str, label: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "{label} contains invalid characters"
    );
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadyInfo {
    resumed: bool,
    session_id: String,
}

/// Session resuming configuration returned by Lavalink.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SessionConfig {
    pub resuming: bool,
    pub timeout: u64,
}

/// A track returned by a Lavalink source manager.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub encoded: String,
    pub info: TrackInfo,
    #[serde(default)]
    pub plugin_info: Value,
    #[serde(default)]
    pub user_data: Value,
}

/// Human-readable metadata for a track.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackInfo {
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub is_seekable: bool,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub length: u64,
    #[serde(default)]
    pub is_stream: bool,
    #[serde(default)]
    pub position: u64,
    #[serde(default)]
    pub title: String,
    pub uri: Option<String>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default)]
    pub source_name: String,
}

/// Results returned by Lavalink's `/v4/loadtracks` endpoint.
#[derive(Debug, Clone)]
pub enum TrackLoadResult {
    Track(Track),
    Search(Vec<Track>),
    Playlist {
        name: String,
        tracks: Vec<Track>,
        selected_track: Option<usize>,
        plugin_info: Value,
    },
    Empty,
    Error {
        message: String,
        severity: String,
        cause: String,
        cause_stack_trace: Option<String>,
    },
}

impl TrackLoadResult {
    fn from_value(value: Value) -> Result<Self> {
        let load_type = value["loadType"]
            .as_str()
            .context("Lavalink response is missing loadType")?;
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        match load_type {
            "track" => Ok(Self::Track(serde_json::from_value(data)?)),
            "search" => Ok(Self::Search(serde_json::from_value(data)?)),
            "playlist" => {
                let playlist: PlaylistData = serde_json::from_value(data)?;
                Ok(Self::Playlist {
                    name: playlist.info.name,
                    tracks: playlist.tracks,
                    selected_track: usize::try_from(playlist.info.selected_track).ok(),
                    plugin_info: playlist.plugin_info,
                })
            }
            "empty" => Ok(Self::Empty),
            "error" => {
                let error: LoadError = serde_json::from_value(data)?;
                Ok(Self::Error {
                    message: error.message,
                    severity: error.severity,
                    cause: error.cause,
                    cause_stack_trace: error.cause_stack_trace,
                })
            }
            other => bail!("unknown Lavalink load type: {other}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistData {
    info: PlaylistInfo,
    tracks: Vec<Track>,
    #[serde(default)]
    plugin_info: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistInfo {
    name: String,
    #[serde(default = "no_selected_track")]
    selected_track: i64,
}

fn no_selected_track() -> i64 {
    -1
}

#[derive(Deserialize)]
struct LoadError {
    message: String,
    severity: String,
    cause: String,
    #[serde(default)]
    cause_stack_trace: Option<String>,
}

/// A player returned by Lavalink's REST API.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Player {
    pub guild_id: String,
    pub track: Option<Track>,
    #[serde(default)]
    pub volume: u16,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub state: PlayerState,
    #[serde(default)]
    pub voice: Option<Value>,
    #[serde(default)]
    pub filters: Value,
}

/// Fields that can be changed on a Lavalink player.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerUpdate {
    /// `None` leaves the track alone, `Some(None)` stops it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<Option<TrackUpdate>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<u64>,
    /// `Some(None)` clears a previously set end time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_time: Option<Option<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceConnection>,
}

/// Track information to send to a player.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackUpdate {
    pub encoded: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_data: Option<Value>,
}

impl TrackUpdate {
    pub fn new(encoded: impl Into<String>) -> Self {
        Self {
            encoded: encoded.into(),
            user_data: None,
        }
    }
}

/// Discord voice credentials expected by Lavalink.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceConnection {
    pub token: String,
    pub endpoint: String,
    pub session_id: String,
    pub channel_id: Option<String>,
}

/// Current time and playback position for a player.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub position: u64,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub ping: Option<i64>,
}

/// Lavalink server version information.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LavalinkVersion {
    pub semver: String,
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    #[serde(default)]
    pub pre_release: Option<String>,
    #[serde(default)]
    pub build: Option<String>,
}

/// Build and capability information for a Lavalink server.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LavalinkInfo {
    pub version: LavalinkVersion,
    pub build_time: i64,
    #[serde(default)]
    pub git: Option<LavalinkGit>,
    pub jvm: String,
    pub lavaplayer: String,
    #[serde(default)]
    pub source_managers: Vec<String>,
    #[serde(default)]
    pub filters: Vec<String>,
    #[serde(default)]
    pub plugins: Vec<LavalinkPlugin>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LavalinkGit {
    pub branch: String,
    pub commit: String,
    pub commit_time: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LavalinkPlugin {
    pub name: String,
    pub version: String,
}

/// Memory statistics reported by Lavalink.
#[derive(Debug, Clone, Deserialize)]
pub struct LavalinkMemory {
    pub free: u64,
    pub used: u64,
    pub allocated: u64,
    pub reservable: u64,
}

/// CPU statistics reported by Lavalink.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LavalinkCpu {
    pub cores: u32,
    pub system_load: f64,
    pub lavalink_load: f64,
}

/// Frame statistics included in WebSocket stats events when players exist.
#[derive(Debug, Clone, Deserialize)]
pub struct LavalinkFrameStats {
    pub sent: u64,
    pub nulled: u64,
    pub deficit: i64,
}

/// Server statistics from REST or WebSocket.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LavalinkStats {
    pub players: u32,
    pub playing_players: u32,
    pub uptime: u64,
    pub memory: LavalinkMemory,
    pub cpu: LavalinkCpu,
    #[serde(default)]
    pub frame_stats: Option<LavalinkFrameStats>,
}

/// Current status of the node's optional IP route planner.
#[derive(Debug, Clone, Deserialize)]
pub struct RoutePlannerStatus {
    #[serde(rename = "class")]
    pub planner_class: Option<String>,
    #[serde(default)]
    pub details: Option<Value>,
}

/// Events emitted by Lavalink's WebSocket API.
#[derive(Debug, Clone)]
pub enum LavalinkEvent {
    Ready {
        resumed: bool,
        session_id: String,
    },
    PlayerUpdate {
        guild_id: String,
        state: PlayerState,
    },
    Track {
        guild_id: String,
        event_type: String,
        track: Option<Box<Track>>,
        data: Value,
    },
    Stats(LavalinkStats),
    ConnectionLost(String),
    Other(Value),
}

impl LavalinkEvent {
    fn from_value(value: Value) -> Result<Self> {
        let op = value["op"].as_str().unwrap_or_default();
        match op {
            "ready" => {
                let ready: ReadyInfo = serde_json::from_value(value)?;
                Ok(Self::Ready {
                    resumed: ready.resumed,
                    session_id: ready.session_id,
                })
            }
            "playerUpdate" => {
                let guild_id = value["guildId"]
                    .as_str()
                    .context("player update is missing guildId")?
                    .to_owned();
                let state = serde_json::from_value(value["state"].clone())
                    .context("invalid Lavalink player update")?;
                Ok(Self::PlayerUpdate { guild_id, state })
            }
            "event" => {
                let guild_id = value["guildId"]
                    .as_str()
                    .context("track event is missing guildId")?
                    .to_owned();
                let event_type = value["type"]
                    .as_str()
                    .context("track event is missing type")?
                    .to_owned();
                let track = value
                    .get("track")
                    .filter(|track| !track.is_null())
                    .cloned()
                    .map(serde_json::from_value)
                    .map(|track| track.map(Box::new))
                    .transpose()
                    .context("invalid track event track")?;
                Ok(Self::Track {
                    guild_id,
                    event_type,
                    track,
                    data: value,
                })
            }
            "stats" => Ok(Self::Stats(
                serde_json::from_value(value).context("invalid Lavalink stats event")?,
            )),
            _ => Ok(Self::Other(value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        sync::mpsc as async_mpsc,
    };
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            handshake::server::{Request, Response},
            http::HeaderMap,
        },
    };

    #[derive(Clone)]
    struct RequestRecord {
        method: String,
        path: String,
        body: Value,
        authorization: String,
    }

    async fn local_node(
        close_first_socket: bool,
    ) -> (
        String,
        async_mpsc::UnboundedReceiver<RequestRecord>,
        async_mpsc::UnboundedReceiver<HeaderMap>,
        JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (requests_tx, requests_rx) = async_mpsc::unbounded_channel();
        let (headers_tx, headers_rx) = async_mpsc::unbounded_channel();
        let websocket_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let requests = requests_tx.clone();
                let headers = headers_tx.clone();
                let websocket_count = websocket_count.clone();
                tokio::spawn(async move {
                    let mut stream = stream;
                    let mut peek = [0; 128];
                    let Ok(count) = stream.peek(&mut peek).await else {
                        return;
                    };
                    if String::from_utf8_lossy(&peek[..count]).starts_with("GET /v4/websocket ") {
                        let number =
                            websocket_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let socket = accept_hdr_async(
                            stream,
                            move |request: &Request, response: Response| {
                                let _ = headers.send(request.headers().clone());
                                Ok(response)
                            },
                        )
                        .await;
                        let Ok(mut socket) = socket else {
                            return;
                        };
                        let _ = socket
                            .send(Message::Text(
                                serde_json::json!({
                                    "op":"ready",
                                    "resumed":number > 0,
                                    "sessionId":"test-session"
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;
                        if close_first_socket && number == 0 {
                            let _ = socket
                                .send(Message::Text(
                                    serde_json::json!({
                                        "op":"event",
                                        "type":"TrackStartEvent",
                                        "guildId":"123",
                                        "track":{
                                            "encoded":"encoded-track",
                                            "info":{"title":"Song"}
                                        }
                                    })
                                    .to_string()
                                    .into(),
                                ))
                                .await;
                            let _ = socket.close(None).await;
                            return;
                        }
                        while socket.next().await.is_some() {}
                    } else {
                        let Ok(record) = read_request(&mut stream).await else {
                            return;
                        };
                        let _ = requests.send(record.clone());
                        let route = String::from_utf8_lossy(&peek[..count]);
                        let (status, body) = if route.contains("/v4/loadtracks") {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "loadType":"track",
                                    "data":{
                                        "encoded":"encoded-track",
                                        "info":{"title":"Song","uri":"https://example.test/song"}
                                    }
                                })
                                .to_string(),
                            )
                        } else if route.contains("/v4/decodetracks") {
                            (
                                "200 OK",
                                serde_json::json!([{
                                    "encoded":"decoded-track",
                                    "info":{"title":"Decoded"}
                                }])
                                .to_string(),
                            )
                        } else if route.contains("/v4/decodetrack") {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "encoded":"decoded-track",
                                    "info":{"title":"Decoded"}
                                })
                                .to_string(),
                            )
                        } else if route.contains("/v4/info") {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "version":{
                                        "semver":"4.0.0",
                                        "major":4,
                                        "minor":0,
                                        "patch":0
                                    },
                                    "buildTime":1,
                                    "git":{"branch":"main","commit":"abc","commitTime":2},
                                    "jvm":"21",
                                    "lavaplayer":"2",
                                    "sourceManagers":["youtube"],
                                    "filters":["equalizer"],
                                    "plugins":[{"name":"plugin","version":"1"}]
                                })
                                .to_string(),
                            )
                        } else if route.contains("/v4/stats") {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "players":1,
                                    "playingPlayers":1,
                                    "uptime":100,
                                    "memory":{"free":1,"used":2,"allocated":3,"reservable":4},
                                    "cpu":{"cores":2,"systemLoad":0.1,"lavalinkLoad":0.2}
                                })
                                .to_string(),
                            )
                        } else if route.contains("/version") {
                            ("200 OK", "4.0.0".to_owned())
                        } else if route.contains("/sessions/")
                            && !route.contains("/players/")
                            && record.method == "PATCH"
                        {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "resuming":record.body["resuming"],
                                    "timeout":record.body["timeout"]
                                })
                                .to_string(),
                            )
                        } else if body_response(&peek[..count]) {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "guildId":"123",
                                    "track":{
                                        "encoded":"encoded-track",
                                        "info":{"title":"Song"}
                                    },
                                    "volume":100,
                                    "paused":false,
                                    "state":{"time":10,"position":5,"connected":true}
                                })
                                .to_string(),
                            )
                        } else {
                            ("204 No Content", String::new())
                        };
                        let response = format!(
                            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\ncontent-type: application/json\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes()).await;
                    }
                });
            }
        });
        (address, requests_rx, headers_rx, task)
    }

    async fn read_request(stream: &mut TcpStream) -> Result<RequestRecord> {
        let mut bytes = Vec::new();
        let mut chunk = [0; 2048];
        let (headers_end, content_length) = loop {
            let count = stream.read(&mut chunk).await?;
            ensure!(count > 0, "client closed before HTTP request");
            bytes.extend_from_slice(&chunk[..count]);
            if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if bytes.len() >= end + 4 + content_length {
                    break (end, content_length);
                }
            }
        };
        let headers = String::from_utf8_lossy(&bytes[..headers_end]);
        let mut lines = headers.lines();
        let mut first = lines
            .next()
            .context("missing request line")?
            .split_whitespace();
        let method = first.next().context("missing request method")?.to_owned();
        let path = first.next().context("missing request path")?.to_owned();
        let authorization = lines
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("authorization")
                    .then(|| value.trim().to_owned())
            })
            .unwrap_or_default();
        let body = if content_length == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&bytes[headers_end + 4..headers_end + 4 + content_length])?
        };
        Ok(RequestRecord {
            method,
            path,
            body,
            authorization,
        })
    }

    fn body_response(peek: &[u8]) -> bool {
        String::from_utf8_lossy(peek).contains("/players/")
    }

    async fn client(address: String) -> LavalinkClient {
        LavalinkClient::connect(LavalinkConfig::new(address, "secret", "123"))
            .await
            .unwrap()
    }

    #[test]
    fn parses_track_search_playlist_empty_and_error_responses() {
        let track = serde_json::json!({
            "encoded":"encoded-track",
            "info":{"title":"Song","uri":"https://example.test/song"}
        });
        let parsed = TrackLoadResult::from_value(serde_json::json!({
            "loadType":"track",
            "data":track
        }))
        .unwrap();
        assert!(matches!(parsed, TrackLoadResult::Track(track) if track.info.title == "Song"));

        let parsed = TrackLoadResult::from_value(serde_json::json!({
            "loadType":"search",
            "data":[track]
        }))
        .unwrap();
        assert!(matches!(parsed, TrackLoadResult::Search(tracks) if tracks.len() == 1));

        let parsed = TrackLoadResult::from_value(serde_json::json!({
            "loadType":"playlist",
            "data":{"info":{"name":"Mix","selectedTrack":0},"tracks":[track]}
        }))
        .unwrap();
        assert!(matches!(
            parsed,
            TrackLoadResult::Playlist {
                name,
                tracks,
                selected_track: Some(0),
                ..
            } if name == "Mix" && tracks.len() == 1
        ));
        let parsed = TrackLoadResult::from_value(serde_json::json!({
            "loadType":"playlist",
            "data":{"info":{"name":"Mix","selectedTrack":-1},"tracks":[]}
        }))
        .unwrap();
        assert!(matches!(
            parsed,
            TrackLoadResult::Playlist {
                selected_track: None,
                ..
            }
        ));

        assert!(matches!(
            TrackLoadResult::from_value(serde_json::json!({"loadType":"empty","data":{}})).unwrap(),
            TrackLoadResult::Empty
        ));
        assert!(matches!(
            TrackLoadResult::from_value(serde_json::json!({
                "loadType":"error",
                "data":{"message":"bad source","severity":"common","cause":"not found"}
            }))
            .unwrap(),
            TrackLoadResult::Error{message, ..} if message == "bad source"
        ));
    }

    #[test]
    fn decodes_player_and_track_events() {
        let event = LavalinkEvent::from_value(serde_json::json!({
            "op":"playerUpdate",
            "guildId":"123",
            "state":{"time":10,"position":5,"connected":true}
        }))
        .unwrap();
        assert!(matches!(
            event,
            LavalinkEvent::PlayerUpdate { guild_id, state }
                if guild_id == "123" && state.position == 5
        ));

        let event = LavalinkEvent::from_value(serde_json::json!({
            "op":"event",
            "type":"TrackStartEvent",
            "guildId":"123",
            "track":{"encoded":"track","info":{"title":"Song"}}
        }))
        .unwrap();
        assert!(matches!(
            event,
            LavalinkEvent::Track { event_type, track:Some(track), .. }
                if event_type == "TrackStartEvent" && track.info.title == "Song"
        ));
    }

    #[test]
    fn validates_ids_before_using_them_in_paths() {
        assert!(validate_id("123456789", "guild ID").is_ok());
        assert!(validate_id("session-123_a", "session ID").is_ok());
        assert!(validate_id("../admin", "guild ID").is_err());
        assert!(validate_id("", "guild ID").is_err());
    }

    #[test]
    fn player_updates_omit_unchanged_fields_and_preserve_explicit_nulls() {
        assert_eq!(
            serde_json::to_value(PlayerUpdate::default()).unwrap(),
            serde_json::json!({})
        );
        assert_eq!(
            serde_json::to_value(PlayerUpdate {
                track: Some(None),
                end_time: Some(None),
                ..PlayerUpdate::default()
            })
            .unwrap(),
            serde_json::json!({"track":null,"endTime":null})
        );
    }

    #[tokio::test]
    async fn client_authenticates_searches_and_controls_a_player() {
        let (address, mut requests, mut headers, server) = local_node(false).await;
        let client = client(address).await;
        assert!(matches!(
            client.next_event().await.unwrap(),
            LavalinkEvent::Ready {
                resumed: false,
                session_id
            } if session_id == "test-session"
        ));
        let handshake = headers.recv().await.unwrap();
        assert_eq!(handshake["authorization"], "secret");
        assert_eq!(handshake["user-id"], "123");
        assert_eq!(
            handshake["client-name"],
            format!("zynx/{}", env!("CARGO_PKG_VERSION"))
        );

        let resume = requests.recv().await.unwrap();
        assert_eq!(resume.method, "PATCH");
        assert_eq!(resume.path, "/v4/sessions/test-session");
        assert_eq!(resume.body["resuming"], true);
        assert_eq!(resume.body["timeout"], DEFAULT_RESUME_TIMEOUT);

        let TrackLoadResult::Track(track) = client.load_tracks("ytsearch: song").await.unwrap()
        else {
            panic!("expected a single loaded track");
        };
        assert_eq!(track.info.title, "Song");
        let search = requests.recv().await.unwrap();
        assert_eq!(search.method, "GET");
        assert!(
            search
                .path
                .starts_with("/v4/loadtracks?identifier=ytsearch")
        );
        assert_eq!(search.authorization, "secret");
        let decoded = client.decode_track("encoded-track").await.unwrap();
        assert_eq!(decoded.info.title, "Decoded");
        assert!(
            requests
                .recv()
                .await
                .unwrap()
                .path
                .starts_with("/v4/decodetrack?encodedTrack=")
        );
        let decoded = client
            .decode_tracks(&["encoded-track".to_owned()])
            .await
            .unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(
            requests.recv().await.unwrap().body,
            serde_json::json!(["encoded-track"])
        );
        assert_eq!(client.info().await.unwrap().version.semver, "4.0.0");
        assert!(requests.recv().await.unwrap().path.starts_with("/v4/info"));
        assert_eq!(client.version().await.unwrap(), "4.0.0");
        assert_eq!(requests.recv().await.unwrap().path, "/version");
        assert_eq!(client.stats().await.unwrap().players, 1);
        assert_eq!(requests.recv().await.unwrap().path, "/v4/stats");
        assert!(client.route_planner_status().await.unwrap().is_none());
        assert_eq!(
            requests.recv().await.unwrap().path,
            "/v4/routeplanner/status"
        );
        client.free_failed_address("1.2.3.4").await.unwrap();
        let free_address = requests.recv().await.unwrap();
        assert_eq!(free_address.path, "/v4/routeplanner/free/address");
        assert_eq!(free_address.body["address"], "1.2.3.4");
        client.free_all_failed_addresses().await.unwrap();
        assert_eq!(
            requests.recv().await.unwrap().path,
            "/v4/routeplanner/free/all"
        );

        client.play("123", &track).await.unwrap();
        assert_eq!(
            requests.recv().await.unwrap().body["track"]["encoded"],
            "encoded-track"
        );
        client.play_if_idle("123", &track).await.unwrap();
        let no_replace = requests.recv().await.unwrap();
        assert!(no_replace.path.ends_with("?noReplace=true"));
        client.set_paused("123", true).await.unwrap();
        assert_eq!(requests.recv().await.unwrap().body["paused"], true);
        client.seek("123", 15_000).await.unwrap();
        assert_eq!(requests.recv().await.unwrap().body["position"], 15_000);
        client.set_volume("123", 250).await.unwrap();
        assert_eq!(requests.recv().await.unwrap().body["volume"], 250);
        client
            .set_filters("123", serde_json::json!({"volume":0.8}))
            .await
            .unwrap();
        assert_eq!(
            requests.recv().await.unwrap().body["filters"]["volume"],
            0.8
        );
        assert_eq!(client.player("123").await.unwrap().guild_id, "123");
        assert_eq!(
            requests.recv().await.unwrap().path,
            "/v4/sessions/test-session/players/123"
        );
        assert_eq!(
            client.update_session(false, 0).await.unwrap(),
            SessionConfig {
                resuming: false,
                timeout: 0,
            }
        );
        let update_session = requests.recv().await.unwrap();
        assert_eq!(update_session.path, "/v4/sessions/test-session");
        assert_eq!(
            update_session.body,
            serde_json::json!({"resuming":false,"timeout":0})
        );
        client
            .update_voice(
                "123",
                "voice-session",
                "456",
                "voice.example",
                "voice-token",
            )
            .await
            .unwrap();
        let voice = requests.recv().await.unwrap().body;
        assert_eq!(voice["voice"]["sessionId"], "voice-session");
        assert_eq!(voice["voice"]["channelId"], "456");
        client.stop("123").await.unwrap();
        assert!(requests.recv().await.unwrap().body["track"].is_null());
        client.destroy_player("123").await.unwrap();
        let delete = requests.recv().await.unwrap();
        assert_eq!(delete.method, "DELETE");
        assert_eq!(delete.path, "/v4/sessions/test-session/players/123");
        client.close().await;
        server.abort();
    }

    #[tokio::test]
    async fn reconnects_with_the_previous_session_id() {
        let (address, _requests, mut headers, server) = local_node(true).await;
        let client = client(address).await;
        assert!(matches!(
            client.next_event().await.unwrap(),
            LavalinkEvent::Ready { resumed: false, .. }
        ));
        assert!(matches!(
            client.next_event().await.unwrap(),
            LavalinkEvent::Track {
                event_type,
                ..
            } if event_type == "TrackStartEvent"
        ));
        let resumed = timeout(Duration::from_secs(5), async {
            loop {
                if matches!(
                    client.next_event().await.unwrap(),
                    LavalinkEvent::Ready { resumed: true, .. }
                ) {
                    break;
                }
            }
        })
        .await;
        assert!(
            resumed.is_ok(),
            "client did not resume the Lavalink session"
        );
        let initial_headers = headers.recv().await.unwrap();
        let resumed_headers = headers.recv().await.unwrap();
        assert!(!initial_headers.contains_key("session-id"));
        assert_eq!(resumed_headers["session-id"], "test-session");
        client.close().await;
        server.abort();
    }

    #[tokio::test]
    async fn pairs_discord_voice_events_and_ignores_other_members() {
        let (address, mut requests, _headers, server) = local_node(false).await;
        let client = client(address).await;
        client.next_event().await.unwrap();
        requests.recv().await.unwrap();

        let state: APIVoiceState = serde_json::from_value(serde_json::json!({
            "guild_id":"123",
            "user_id":"123",
            "channel_id":"456",
            "session_id":"discord-session",
            "deaf":false,
            "mute":false,
            "self_deaf":false,
            "self_mute":false,
            "self_video":false,
            "suppress":false,
            "request_to_speak_timestamp":null
        }))
        .unwrap();
        assert!(client.voice_state_update(&state).await.unwrap().is_none());
        let server_update = GatewayVoiceServerUpdateDispatchData {
            token: "discord-token".into(),
            guild_id: "123".into(),
            endpoint: Some("voice.example".into()),
        };
        assert!(
            client
                .voice_server_update(&server_update)
                .await
                .unwrap()
                .is_some()
        );
        let request = requests.recv().await.unwrap();
        assert_eq!(request.body["voice"]["sessionId"], "discord-session");
        assert_eq!(request.body["voice"]["channelId"], "456");
        assert_eq!(request.body["voice"]["token"], "discord-token");

        let mut disconnected = state.clone();
        disconnected.base.channel_id = None;
        assert!(
            client
                .voice_state_update(&disconnected)
                .await
                .unwrap()
                .is_some()
        );
        assert!(requests.recv().await.unwrap().body["voice"]["channelId"].is_null());

        let mut other_member = state.clone();
        other_member.base.user_id = "987".into();
        assert!(
            client
                .voice_state_update(&other_member)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            client
                .voice_server_update(&GatewayVoiceServerUpdateDispatchData {
                    endpoint: None,
                    ..server_update
                })
                .await
                .unwrap()
                .is_none()
        );
        assert!(client.voice_state_update(&state).await.unwrap().is_none());
        assert!(
            client
                .voice_server_update(&GatewayVoiceServerUpdateDispatchData {
                    endpoint: Some("voice2.example".into()),
                    token: "new-token".into(),
                    guild_id: "123".into(),
                })
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            requests.recv().await.unwrap().body["voice"]["endpoint"],
            "voice2.example"
        );
        client.close().await;
        server.abort();
    }
}
