//! Discord voice Gateway control and optional outgoing audio.
use crate::models::gateway::GatewayDispatchEvents as Event;
#[cfg(feature = "voice")]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
#[cfg(feature = "voice")]
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
#[cfg(feature = "voice")]
use davey::{DaveSession, ProposalsOperationType};
#[cfg(feature = "voice")]
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::Mutex;
#[cfg(feature = "voice")]
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;
#[cfg(feature = "voice")]
use tokio::{net::UdpSocket, sync::oneshot, time::timeout};
#[cfg(feature = "voice")]
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

#[cfg(feature = "voice")]
const MODE: &str = "aead_xchacha20_poly1305_rtpsize";
#[cfg(feature = "voice")]
const WAIT: Duration = Duration::from_secs(30);

#[derive(Default)]
struct State {
    writer: Option<mpsc::Sender<Message>>,
    user: String,
    #[cfg(feature = "voice")]
    calls: HashMap<String, mpsc::UnboundedSender<Value>>,
}

/// Voice sessions on the current shard. Join from a handler for the target guild.
#[derive(Default)]
pub struct Voice(Mutex<State>);

fn change(guild: &str, channel: Option<&str>) -> Message {
    Message::Text(json!({"op":4,"d":{"guild_id":guild,"channel_id":channel,"self_mute":false,"self_deaf":true}}).to_string().into())
}

impl Voice {
    pub(crate) fn attach(&self, writer: mpsc::Sender<Message>) {
        self.0.lock().unwrap().writer = Some(writer);
    }

    /// Ask Discord to join a channel without opening Zynx's audio connection.
    ///
    /// Use this with Lavalink or another external audio server, then forward
    /// `VOICE_STATE_UPDATE` and `VOICE_SERVER_UPDATE` events to that server.
    pub async fn join_channel(&self, guild: &str, channel: &str) -> Result<()> {
        let writer = {
            let state = self.0.lock().unwrap();
            ensure!(!state.user.is_empty(), "gateway is not ready");
            let writer = state.writer.clone().context("gateway disconnected")?;
            #[cfg(feature = "voice")]
            ensure!(
                !state.calls.contains_key(guild),
                "Zynx is already connected to voice in this guild"
            );
            writer
        };
        writer
            .send(change(guild, Some(channel)))
            .await
            .context("gateway disconnected")
    }

    /// Ask Discord to leave a channel joined with [`Self::join_channel`].
    pub async fn leave_channel(&self, guild: &str) -> Result<()> {
        let writer = {
            let state = self.0.lock().unwrap();
            ensure!(!state.user.is_empty(), "gateway is not ready");
            state.writer.clone().context("gateway disconnected")?
        };
        writer
            .send(change(guild, None))
            .await
            .context("gateway disconnected")
    }

    pub(crate) fn observe(&self, event: &Event, raw: &str) {
        #[cfg(feature = "voice")]
        if !matches!(
            event,
            Event::Ready | Event::VoiceServerUpdate | Event::VoiceStateUpdate
        ) {
            return;
        }
        #[cfg(not(feature = "voice"))]
        if *event != Event::Ready {
            return;
        }
        let Ok(data) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        let mut state = self.0.lock().unwrap();
        if *event == Event::Ready {
            #[cfg(feature = "voice")]
            state.calls.clear();
            state.user = data["user"]["id"].as_str().unwrap_or_default().into();
            return;
        }
        #[cfg(feature = "voice")]
        {
            if *event == Event::VoiceStateUpdate && data["user_id"] != state.user {
                return;
            }
            if let Some(guild) = data["guild_id"].as_str()
                && let Some(tx) = state.calls.get(guild)
            {
                let _ = tx.send(data);
            }
        }
    }

    /// Keep the returned call alive for as long as audio should be sent.
    #[cfg(feature = "voice")]
    pub async fn join(self: &Arc<Self>, guild: &str, channel: &str) -> Result<Call> {
        let (tx, mut updates) = mpsc::unbounded_channel();
        let (writer, user) = {
            let mut state = self.0.lock().unwrap();
            let writer = state.writer.clone().context("gateway disconnected")?;
            ensure!(
                !state.calls.contains_key(guild),
                "already joined this guild"
            );
            ensure!(!state.user.is_empty(), "gateway is not ready");
            state.calls.insert(guild.into(), tx.clone());
            (writer, state.user.clone())
        };
        let (audio, rx) = mpsc::channel(5);
        let mut call = Call {
            guild: guild.into(),
            owner: self.clone(),
            updates: tx.clone(),
            audio: Some(audio),
            task: None,
        };
        writer.send(change(guild, Some(channel))).await?;
        let (session, endpoint, token) = timeout(WAIT, handshake(&mut updates, channel)).await??;
        let url = format!("wss://{}/?v=8", endpoint.trim_end_matches(":443"));
        let (ws, _) = timeout(
            WAIT,
            tokio_tungstenite::connect_async_tls_with_config(
                url,
                None,
                true,
                Some(crate::gateway::ws::connector()?),
            ),
        )
        .await??;
        let identify = json!({"op":0,"d":{"server_id":guild,"user_id":user,"session_id":session,"token":token,"max_dave_protocol_version":1}});
        let dave = DaveSession::new(1.try_into()?, user.parse()?, channel.parse()?, None)?;
        let (ready, wait) = oneshot::channel();
        let channel = channel.to_owned();
        call.task = Some(tokio::spawn(async move {
            let result = run(ws, identify, dave, rx, ready);
            tokio::pin!(result);
            loop {
                tokio::select! {
                    outcome = &mut result => return outcome,
                    update = updates.recv() => {
                        let data = update.context("voice session ended")?;
                        ensure!(data["channel_id"] == channel, "voice channel or server changed, rejoin required");
                    }
                }
            }
        }));
        if timeout(WAIT, wait).await?.is_err() {
            call.task.take().unwrap().await??;
            bail!("voice session ended before initialization")
        }
        Ok(call)
    }
}

#[cfg(feature = "voice")]
async fn handshake(
    rx: &mut mpsc::UnboundedReceiver<Value>,
    channel: &str,
) -> Result<(String, String, String)> {
    let mut session = None;
    let mut server = None;
    while let Some(data) = rx.recv().await {
        if data.get("channel_id").is_some() {
            ensure!(data["channel_id"] == channel, "voice join rejected");
            session = data["session_id"].as_str().map(str::to_owned);
        } else if let (Some(endpoint), Some(token)) =
            (data["endpoint"].as_str(), data["token"].as_str())
        {
            server = Some((endpoint.to_owned(), token.to_owned()));
        }
        if let (Some(id), Some((host, token))) = (&session, &server) {
            return Ok((id.clone(), host.clone(), token.clone()));
        }
    }
    bail!("gateway closed during join")
}

/// Dropping a call stops playback and requests a disconnect.
#[cfg(feature = "voice")]
pub struct Call {
    owner: Arc<Voice>,
    guild: String,
    updates: mpsc::UnboundedSender<Value>,
    audio: Option<mpsc::Sender<Vec<u8>>>,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}

#[cfg(feature = "voice")]
impl Call {
    /// Wait for queued frames, then disconnect from the voice channel.
    pub async fn finish(mut self) -> Result<()> {
        self.audio.take();
        let mut task = self.task.take().context("missing voice task")?;
        let playback = match timeout(WAIT, &mut task).await {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => Err(error.into()),
            Err(error) => {
                task.abort();
                Err(error.into())
            }
        };
        let disconnect = self.disconnect().await;
        playback?;
        disconnect
    }

    /// Queue a single 20 ms encoded Opus frame. Playback is paced internally.
    pub async fn send_opus(&self, frame: &[u8]) -> Result<()> {
        ensure!(
            !frame.is_empty() && frame.len() <= 1275,
            "invalid Opus frame length"
        );
        timeout(
            WAIT,
            self.audio.as_ref().context("closed")?.send(frame.to_vec()),
        )
        .await?
        .context("voice session closed")
    }

    async fn disconnect(&mut self) -> Result<()> {
        if let Some(writer) = self.take_writer() {
            writer
                .send(change(&self.guild, None))
                .await
                .context("gateway disconnected")?;
        }
        Ok(())
    }

    fn take_writer(&mut self) -> Option<mpsc::Sender<Message>> {
        let mut state = self.owner.0.lock().unwrap();
        if state
            .calls
            .get(&self.guild)
            .is_some_and(|tx| tx.same_channel(&self.updates))
        {
            state.calls.remove(&self.guild);
            state.writer.clone()
        } else {
            None
        }
    }
}

#[cfg(feature = "voice")]
impl Drop for Call {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort()
        }
        if let Some(writer) = self.take_writer() {
            let _ = writer.try_send(change(&self.guild, None));
        }
    }
}

#[cfg(feature = "voice")]
async fn discover(data: &Value) -> Result<(UdpSocket, Message)> {
    ensure!(
        data["modes"]
            .as_array()
            .is_some_and(|m| m.iter().any(|v| v == MODE)),
        "unsupported voice transport"
    );
    let ip: std::net::IpAddr = serde_json::from_value(data["ip"].clone())?;
    let port: u16 = serde_json::from_value(data["port"].clone())?;
    let ssrc: u32 = serde_json::from_value(data["ssrc"].clone())?;
    let udp = UdpSocket::bind(if ip.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).await?;
    udp.connect((ip, port)).await?;
    let mut buf = [0u8; 74];
    buf[..4].copy_from_slice(&[0, 1, 0, 70]);
    buf[4..8].copy_from_slice(&ssrc.to_be_bytes());
    udp.send(&buf).await?;
    ensure!(
        timeout(Duration::from_secs(5), udp.recv(&mut buf)).await?? == 74
            && buf[..4] == [0, 2, 0, 70]
            && buf[4..8] == ssrc.to_be_bytes(),
        "invalid discovery response"
    );
    let address = std::str::from_utf8(&buf[8..72])?
        .trim_end_matches('\0')
        .parse::<std::net::IpAddr>()?;
    let port = u16::from_be_bytes([buf[72], buf[73]]);
    Ok((
        udp,
        command(
            1,
            json!({"protocol":"udp","data":{"address":address,"port":port,"mode":MODE}}),
        ),
    ))
}

#[cfg(feature = "voice")]
fn command(op: u8, data: Value) -> Message {
    Message::Text(json!({"op":op,"d":data}).to_string().into())
}

#[cfg(feature = "voice")]
fn binary(op: u8, payload: Vec<u8>) -> Message {
    let mut data = vec![op];
    data.extend(payload);
    Message::Binary(data.into())
}

#[cfg(feature = "voice")]
fn transition(session: &mut DaveSession, id: u16, version: u16) -> Result<Option<Message>> {
    session.prepare_transition(id, version)?;
    Ok((id != 0).then(|| command(23, json!({"transition_id":id}))))
}

#[cfg(feature = "voice")]
fn mls(session: &mut DaveSession, op: u8, data: &[u8]) -> Result<Option<Message>> {
    match op {
        25 => session.set_external_sender(data)?,
        27 => {
            let (&kind, proposals) = data.split_first().context("missing proposal kind")?;
            let action = match kind {
                0 => ProposalsOperationType::APPEND,
                1 => ProposalsOperationType::REVOKE,
                _ => bail!("invalid proposal kind"),
            };
            if let Some(mut out) = session.process_proposals(action, proposals, None)? {
                if let Some(welcome) = out.welcome {
                    out.commit.extend(welcome)
                }
                return Ok(Some(binary(28, out.commit)));
            }
        }
        29 | 30 => {
            ensure!(data.len() >= 2, "missing transition id");
            let id = u16::from_be_bytes([data[0], data[1]]);
            if op == 29 {
                session.process_commit(&data[2..])?;
            } else {
                session.process_welcome(&data[2..], None)?;
            }
            return transition(session, id, 1);
        }
        _ => {}
    }
    Ok(None)
}

#[cfg(feature = "voice")]
struct Transport {
    socket: UdpSocket,
    cipher: XChaCha20Poly1305,
    ssrc: u32,
    counter: u32,
}

#[cfg(feature = "voice")]
impl Transport {
    async fn send(&mut self, frame: &[u8], timestamp: u32) -> Result<()> {
        let n = self.counter;
        self.counter = n.checked_add(1).context("voice session expired")?;
        let mut packet = vec![0x80, 0x78];
        packet.extend((n as u16).to_be_bytes());
        packet.extend(timestamp.to_be_bytes());
        packet.extend(self.ssrc.to_be_bytes());
        let mut nonce = [0u8; 24];
        nonce[..4].copy_from_slice(&n.to_be_bytes());
        let encrypted = self
            .cipher
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: frame,
                    aad: &packet,
                },
            )
            .map_err(|_| anyhow::anyhow!("voice encryption failed"))?;
        packet.extend(encrypted);
        packet.extend(n.to_be_bytes());
        self.socket.send(&packet).await?;
        Ok(())
    }
}

#[cfg(feature = "voice")]
async fn run<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut ws: WebSocketStream<S>,
    identify: Value,
    mut session: DaveSession,
    mut audio: mpsc::Receiver<Vec<u8>>,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    ws.send(Message::Text(identify.to_string().into())).await?;
    let mut ready = Some(ready);
    let mut discovery = None;
    let mut transport: Option<Transport> = None;
    let mut seq = -1i64;
    let mut heartbeat = tokio::time::interval(WAIT);
    heartbeat.reset();
    let mut awaiting_ack = false;
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut time = 0u32;
    let mut silence = 0;
    let mut speaking = false;
    loop {
        let incoming = tokio::select! {
            _ = heartbeat.tick() => {
                ensure!(!awaiting_ack,"voice heartbeat timed out");
                let t=SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
                ws.send(command(3,json!({"t":t,"seq_ack":seq}))).await?;
                awaiting_ack = true;
                continue;
            }
            msg = ws.next() => Some(msg.context("voice websocket ended")??),
            _ = tick.tick(), if transport.is_some() && session.can_encrypt() => None,
        };
        if let Some(msg) = incoming {
            match msg {
                Message::Text(text) => {
                    let frame: Value = serde_json::from_str(&text)?;
                    if let Some(s) = frame["seq"].as_i64() {
                        seq = s;
                    }
                    let d = &frame["d"];
                    match frame["op"].as_u64() {
                        Some(8) => {
                            let ms = d["heartbeat_interval"]
                                .as_f64()
                                .context("missing heartbeat interval")?;
                            ensure!((1.0..=120000.0).contains(&ms), "invalid heartbeat interval");
                            heartbeat = tokio::time::interval(Duration::from_millis(ms as u64));
                        }
                        Some(6) => awaiting_ack = false,
                        Some(2) => {
                            let (socket, select) = discover(d).await?;
                            discovery = Some((socket, serde_json::from_value(d["ssrc"].clone())?));
                            ws.send(select).await?;
                        }
                        Some(4) => {
                            ensure!(
                                d["mode"] == MODE && d["dave_protocol_version"] == 1,
                                "unsupported voice session"
                            );
                            let (socket, ssrc) =
                                discovery.take().context("missing UDP discovery")?;
                            let key: [u8; 32] = serde_json::from_value(d["secret_key"].clone())?;
                            transport = Some(Transport {
                                socket,
                                ssrc,
                                cipher: XChaCha20Poly1305::new(&key.into()),
                                counter: 0,
                            });
                            ws.send(binary(26, session.create_key_package()?)).await?;
                            if let Some(tx) = ready.take() {
                                let _ = tx.send(());
                            }
                        }
                        Some(21) => {
                            ensure!(d["protocol_version"] == 1, "unsupported voice transition");
                            if let Some(reply) = transition(
                                &mut session,
                                serde_json::from_value(d["transition_id"].clone())?,
                                1,
                            )? {
                                ws.send(reply).await?;
                            }
                        }
                        Some(22) => {
                            session.execute_transition(serde_json::from_value(
                                d["transition_id"].clone(),
                            )?)?;
                        }
                        Some(24) if d["epoch"] == 1 => {
                            session.reinit(
                                1.try_into()?,
                                session.user_id(),
                                session.channel_id(),
                                None,
                            )?;
                            ws.send(binary(26, session.create_key_package()?)).await?;
                        }
                        _ => {}
                    }
                }
                Message::Binary(bytes) => {
                    ensure!(bytes.len() >= 3, "truncated binary voice frame");
                    seq = u16::from_be_bytes([bytes[0], bytes[1]]) as i64;
                    if let Some(reply) = mls(&mut session, bytes[2], &bytes[3..])? {
                        ws.send(reply).await?;
                    }
                }
                Message::Close(_) => bail!("voice websocket closed"),
                Message::Ping(data) => ws.send(Message::Pong(data)).await?,
                _ => {}
            }
        } else {
            let media = transport.as_mut().unwrap();
            // Each 20 ms frame advances the 48 kHz RTP clock by 960 samples.
            time = time.wrapping_add(960);
            let frame = match audio.try_recv() {
                Ok(frame) => {
                    silence = 5;
                    frame
                }

                Err(_) if silence > 0 => {
                    silence -= 1;
                    vec![0xf8, 0xff, 0xfe]
                }
                Err(_) => {
                    if speaking {
                        ws.send(command(
                            5,
                            json!({"speaking":0,"delay":0,"ssrc":media.ssrc}),
                        ))
                        .await?;
                        speaking = false;
                    }
                    if audio.is_closed() {
                        return Ok(());
                    }
                    continue;
                }
            };
            if !speaking {
                ws.send(command(
                    5,
                    json!({"speaking":1,"delay":0,"ssrc":media.ssrc}),
                ))
                .await?;
                speaking = true;
            }
            let encrypted = session.encrypt_opus(&frame)?;
            media.send(&encrypted, time).await?;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "voice")]
    use tokio_tungstenite::tungstenite::protocol::Role;

    #[cfg(feature = "voice")]
    #[tokio::test]
    async fn handshake_filters_other_users_and_accepts_reversed_order() {
        let voice = Voice::default();
        voice.observe(&Event::Ready, r#"{"user":{"id":"1"}}"#);
        let (tx, mut rx) = mpsc::unbounded_channel();
        voice.0.lock().unwrap().calls.insert("7".into(), tx);
        voice.observe(
            &Event::VoiceServerUpdate,
            r#"{"guild_id":"7","endpoint":"host","token":"fake"}"#,
        );
        voice.observe(
            &Event::VoiceStateUpdate,
            r#"{"user_id":"2","guild_id":"7","channel_id":"3","session_id":"wrong"}"#,
        );
        voice.observe(
            &Event::VoiceStateUpdate,
            r#"{"user_id":"1","guild_id":"7","channel_id":"3","session_id":"right"}"#,
        );
        assert_eq!(handshake(&mut rx, "3").await.unwrap().0, "right");
    }

    #[tokio::test]
    async fn external_audio_can_join_and_leave_through_the_gateway() {
        let voice = Voice::default();
        let (writer, mut outgoing) = mpsc::channel(2);
        voice.attach(writer);
        voice.observe(&Event::Ready, r#"{"user":{"id":"1"}}"#);

        voice.join_channel("guild", "channel").await.unwrap();
        let join: Value =
            serde_json::from_str(outgoing.recv().await.unwrap().to_text().unwrap()).unwrap();
        assert_eq!(join["op"], 4);
        assert_eq!(join["d"]["guild_id"], "guild");
        assert_eq!(join["d"]["channel_id"], "channel");

        voice.leave_channel("guild").await.unwrap();
        let leave: Value =
            serde_json::from_str(outgoing.recv().await.unwrap().to_text().unwrap()).unwrap();
        assert_eq!(leave["op"], 4);
        assert_eq!(leave["d"]["guild_id"], "guild");
        assert!(leave["d"]["channel_id"].is_null());
    }

    #[tokio::test]
    async fn external_audio_requires_a_ready_gateway() {
        let voice = Voice::default();
        assert!(voice.join_channel("guild", "channel").await.is_err());
        assert!(voice.leave_channel("guild").await.is_err());
    }

    #[cfg(feature = "voice")]
    #[tokio::test]
    async fn finish_waits_for_playback_and_disconnects_cleanly() {
        let voice = Arc::new(Voice::default());
        let (writer, mut outgoing) = mpsc::channel(1);
        voice.attach(writer);
        voice.observe(&Event::Ready, r#"{"user":{"id":"1"}}"#);
        let (updates, _receiver) = mpsc::unbounded_channel();
        voice
            .0
            .lock()
            .unwrap()
            .calls
            .insert("guild".into(), updates.clone());
        let (audio, _frames) = mpsc::channel(1);
        let call = Call {
            owner: voice.clone(),
            guild: "guild".into(),
            updates,
            audio: Some(audio),
            task: Some(tokio::spawn(async { Ok(()) })),
        };

        call.finish().await.unwrap();
        let leave: Value =
            serde_json::from_str(outgoing.recv().await.unwrap().to_text().unwrap()).unwrap();
        assert!(leave["d"]["channel_id"].is_null());
        assert!(!voice.0.lock().unwrap().calls.contains_key("guild"));
    }

    #[cfg(feature = "voice")]
    #[tokio::test]
    async fn local_voice_websocket_and_udp_negotiation() {
        timeout(Duration::from_secs(5),async{
            let (a,b)=tokio::io::duplex(16384);
            let client=WebSocketStream::from_raw_socket(a,Role::Client,None).await;
            let mut server=WebSocketStream::from_raw_socket(b,Role::Server,None).await;
            let udp=UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let (_audio,rx)=mpsc::channel(1);
            let (ready,wait)=oneshot::channel();
            let dave=DaveSession::new(1.try_into().unwrap(),1,2,None).unwrap();
            let task=tokio::spawn(run(client,json!({"op":0}),dave,rx,ready));
            assert!(server.next().await.unwrap().unwrap().is_text());
            server.send(command(8,json!({"heartbeat_interval":10000}))).await.unwrap();
            let ping=server.next().await.unwrap().unwrap();
            assert_eq!(serde_json::from_str::<Value>(ping.to_text().unwrap()).unwrap()["op"],3);
            server.send(command(6,json!({}))).await.unwrap();
            server.send(command(2,json!({"ip":"127.0.0.1","port":udp.local_addr().unwrap().port(),"ssrc":7,"modes":[MODE]}))).await.unwrap();
            let mut buf=[0;74];
            let (len,peer)=udp.recv_from(&mut buf).await.unwrap();
            assert_eq!(len,74);
            assert_eq!(&buf[..8],&[0,1,0,70,0,0,0,7]);
            buf[1]=2;
            buf[8..17].copy_from_slice(b"127.0.0.1");
            buf[72..].copy_from_slice(&peer.port().to_be_bytes());
            udp.send_to(&buf,peer).await.unwrap();
            let select=server.next().await.unwrap().unwrap();
            let body:Value=serde_json::from_str(select.to_text().unwrap()).unwrap();
            assert_eq!(body["d"]["data"]["port"],peer.port());
            server.send(command(4,json!({"mode":MODE,"secret_key":vec![0u8;32],"dave_protocol_version":1}))).await.unwrap();
            let package=server.next().await.unwrap().unwrap();
            assert_eq!(package.into_data()[0],26);
            wait.await.unwrap();
            task.abort();
        }).await.unwrap();
    }

    #[cfg(feature = "voice")]
    #[tokio::test]
    async fn rtp_header_and_transport_round_trip() {
        let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket
            .connect(receiver.local_addr().unwrap())
            .await
            .unwrap();
        let mut media = Transport {
            socket,
            cipher: XChaCha20Poly1305::new(&[1; 32].into()),
            ssrc: 17,
            counter: 1,
        };
        media.send(b"frame", 960).await.unwrap();
        let mut packet = [0; 128];
        let n = receiver.recv(&mut packet).await.unwrap();
        assert_eq!(packet[..12], [128, 120, 0, 1, 0, 0, 3, 192, 0, 0, 0, 17]);
        let mut nonce = [0; 24];
        nonce[..4].copy_from_slice(&packet[n - 4..n]);
        let plain = media
            .cipher
            .decrypt(
                (&nonce).into(),
                Payload {
                    msg: &packet[12..n - 4],
                    aad: &packet[..12],
                },
            )
            .unwrap();
        assert_eq!(plain, b"frame");
    }
}
