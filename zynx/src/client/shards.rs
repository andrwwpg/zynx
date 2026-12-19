use super::Client;
use crate::framework::context::{Context, Ctx};
use crate::models::gateway::{GatewayDispatch, GatewayOpcodes};
use futures_util::{StreamExt, future::try_join_all};
use serde_json::value::RawValue;
use std::{sync::Arc, time::Duration};
use twilight_gateway::{ConfigBuilder, Intents, Message, create_iterator, queue::InMemoryQueue};

fn dispatch(text: &str) -> Option<GatewayDispatch<Box<RawValue>>> {
    let event: GatewayDispatch<Box<RawValue>> = serde_json::from_str(text).ok()?;
    (event.op == GatewayOpcodes::Dispatch).then_some(event)
}

#[cfg(feature = "voice")]
async fn forward_voice(
    manager: &songbird::Songbird,
    event: &GatewayDispatch<Box<RawValue>>,
    text: String,
) {
    use crate::models::gateway::GatewayDispatchEvents::{VoiceServerUpdate, VoiceStateUpdate};
    use twilight_gateway::EventTypeFlags as Flags;
    if matches!(event.t, VoiceStateUpdate | VoiceServerUpdate)
        && let Ok(Some(update)) =
            twilight_gateway::parse(text, Flags::VOICE_STATE_UPDATE | Flags::VOICE_SERVER_UPDATE)
    {
        manager.process(&update.into()).await;
    }
}
impl Client {
    /// Run Discord's recommended shard count or an explicit nonzero count.
    /// Each shard preserves handler order and shares REST, cache and identify limits.
    pub async fn login_sharded(&mut self, count: Option<u32>) -> anyhow::Result<()> {
        anyhow::ensure!(count != Some(0), "shard count must be positive");
        let http = self.ctx.http();
        let rest = http.rest();
        let info = rest.gateway().authed().await?.model().await?;
        let total = count.unwrap_or(info.shards);
        let limit = info.session_start_limit;
        let queue = InMemoryQueue::new(
            limit.max_concurrency,
            limit.remaining,
            Duration::from_millis(limit.reset_after),
            limit.total,
        );
        let config = ConfigBuilder::new(
            self.token.clone(),
            Intents::from_bits_retain(self.intents.bits()),
        )
        .queue(queue)
        .build();
        let shards: Vec<_> =
            create_iterator(0..total, total, config, |_, builder| builder.build()).collect();

        let context = Context::new(http.clone());
        #[cfg(feature = "voice")]
        let context = if self
            .intents
            .contains(crate::models::gateway::GatewayIntents::GUILD_VOICE_STATES)
        {
            let user = rest.current_user().await?.model().await?;
            let senders = shards
                .iter()
                .map(|s| (s.id().number(), s.sender()))
                .collect();
            let map = songbird::shards::TwilightMap::new(senders);
            Context {
                voice: Some(Arc::new(songbird::Songbird::twilight(
                    Arc::new(map),
                    user.id,
                ))),
                ..context
            }
        } else {
            context
        };
        let base = Ctx::new(Arc::new(context));
        let router = &self.router;
        let workers = shards.into_iter().map(|mut shard| {
            let ctx = base.clone();
            async move {
                // Keep polling the socket while a handler awaits a voice handshake.
                let (tx, mut rx) = tokio::sync::mpsc::channel(256);
                let read = async {
                    while let Some(frame) = shard.next().await {
                        let Ok(Message::Text(text)) = frame else {
                            continue;
                        };
                        if let Some(event) = dispatch(&text) {
                            #[cfg(feature = "voice")]
                            if let Some(manager) = ctx.voice() {
                                forward_voice(manager, &event, text).await;
                            }
                            tx.try_send(Arc::new(event)).map_err(|_| {
                                anyhow::anyhow!("shard {} handler queue full", shard.id().number())
                            })?;
                        }
                    }
                    anyhow::bail!("shard {} stopped", shard.id().number())
                };
                let handle = async {
                    while let Some(event) = rx.recv().await {
                        router.dispatch(&ctx, event).await;
                    }
                    anyhow::bail!("shard event queue closed")
                };
                tokio::select! { result = read => result, result = handle => result }
            }
        });
        tokio::select! {
            result = try_join_all(workers) => result.map(|_: Vec<()>| ()),
            signal = tokio::signal::ctrl_c() => Ok(signal?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "voice")]
    #[tokio::test]
    async fn gateway_join_combines_voice_events_without_connecting_to_discord() {
        use twilight_gateway::{Shard, ShardId};
        use twilight_model::id::{
            Id,
            marker::{ChannelMarker, GuildMarker, UserMarker},
        };
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let shard = Shard::new(ShardId::ONE, "test".into(), Intents::GUILD_VOICE_STATES);
        let map = songbird::shards::TwilightMap::new([(0, shard.sender())].into());
        let manager = songbird::Songbird::twilight(Arc::new(map), Id::<UserMarker>::new(1));
        let guild = Id::<GuildMarker>::new(2);
        let join = manager.join_gateway(guild, Id::<ChannelMarker>::new(3));
        tokio::pin!(join);
        assert!(futures_util::poll!(&mut join).is_pending());
        for text in [
            r#"{"op":0,"s":1,"t":"VOICE_STATE_UPDATE","d":{"guild_id":"2","channel_id":"3","user_id":"1","session_id":"abc","deaf":false,"mute":false,"self_deaf":false,"self_mute":false,"self_video":false,"suppress":false}}"#,
            r#"{"op":0,"s":2,"t":"VOICE_SERVER_UPDATE","d":{"guild_id":"2","token":"fake","endpoint":"voice.example.org"}}"#,
        ] {
            forward_voice(&manager, &dispatch(text).unwrap(), text.into()).await;
        }
        let (info, _) = tokio::time::timeout(Duration::from_secs(2), join)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(info.session_id, "abc");
        manager.remove(guild).await.unwrap();
    }
    #[test]
    fn only_dispatches_reach_handlers() {
        assert!(dispatch(r#"{"op":11,"d":null}"#).is_none());
        let event = dispatch(r#"{"op":0,"t":"RESUMED","s":42,"d":{}}"#).unwrap();
        assert_eq!(event.s, 42);
    }

    #[tokio::test]
    async fn rejects_zero_before_connecting() {
        let mut client = Client::new("test", crate::models::gateway::GatewayIntents::empty());
        assert_eq!(
            client.login_sharded(Some(0)).await.unwrap_err().to_string(),
            "shard count must be positive"
        );
    }
}
