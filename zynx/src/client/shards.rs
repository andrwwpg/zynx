use super::{Client, Context, Ctx, Gateway};
use crate::gateway::ws;
use serde::Deserialize;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep_until},
};

#[derive(Deserialize)]
struct GatewayInfo {
    shards: u32,
    session_start_limit: Limit,
}
#[derive(Deserialize)]
struct Limit {
    remaining: u32,
    reset_after: u64,
    max_concurrency: u32,
}

/// A bucket serializes IDENTIFY for shard IDs with the same remainder.
pub(super) struct Group {
    total: u32,
    buckets: Vec<Mutex<Instant>>,
    budget: Mutex<(u32, Instant)>,
}

impl Group {
    fn new(info: GatewayInfo, count: Option<u32>) -> anyhow::Result<Self> {
        let limit = info.session_start_limit;
        let total = count.unwrap_or(info.shards);
        anyhow::ensure!(
            total > 0 && limit.max_concurrency > 0,
            "invalid shard count or concurrency"
        );
        let now = Instant::now();
        Ok(Self {
            total,
            buckets: (0..limit.max_concurrency.min(total))
                .map(|_| Mutex::new(now))
                .collect(),
            budget: Mutex::new((
                limit.remaining,
                now + Duration::from_millis(limit.reset_after),
            )),
        })
    }

    async fn reserve(&self, client: &Client) -> anyhow::Result<()> {
        let mut budget = self.budget.lock().await;
        while budget.0 == 0 {
            sleep_until(budget.1).await;
            let info: GatewayInfo = client.ctx.http().get("/gateway/bot").await?;
            let limit = info.session_start_limit;
            *budget = (
                limit.remaining,
                Instant::now() + Duration::from_millis(limit.reset_after.max(1000)),
            );
        }
        budget.0 -= 1;
        Ok(())
    }

    pub(super) async fn connect(&self, client: &Client, id: u32) -> anyhow::Result<Gateway> {
        let mut next = self.buckets[id as usize % self.buckets.len()].lock().await;
        sleep_until(*next).await;
        self.reserve(client).await?;
        let result = ws::connect_shard(
            &client.token,
            client.intents.clone(),
            Some([id, self.total]),
        )
        .await;
        *next = Instant::now() + Duration::from_secs(5);
        result
    }
}

impl Client {
    /// Start a group using Discord's recommendation or a positive shard count.
    pub async fn login_sharded(&mut self, count: Option<u32>) -> anyhow::Result<()> {
        anyhow::ensure!(count != Some(0), "shard count must be positive");
        let group = Group::new(self.ctx.http().get("/gateway/bot").await?, count)?;
        let workers = (0..group.total).map(|id| self.run_shard(id, &group));
        tokio::select! {
            result = futures_util::future::try_join_all(workers) => result.map(|_| ()),
            signal = tokio::signal::ctrl_c() => Ok(signal?),
        }
    }

    async fn run_shard(&self, id: u32, group: &Group) -> anyhow::Result<()> {
        let context = Context {
            shard: Some([id, group.total]),
            ..(*self.ctx.inner).clone()
        };
        #[cfg(any(feature = "voice", feature = "lavalink"))]
        let context = if self
            .intents
            .contains(crate::models::gateway::GatewayIntents::GUILD_VOICE_STATES)
        {
            Context {
                voice: Some(Arc::new(crate::voice::Voice::default())),
                ..context
            }
        } else {
            context
        };
        self.run(&mut None, Some((id, group)), &Ctx::new(Arc::new(context)))
            .await
    }

    pub(super) async fn dispatch_session(&self, gw: &mut Gateway, ctx: &Ctx) -> anyhow::Result<()> {
        #[cfg(any(feature = "voice", feature = "lavalink"))]
        if let Some(voice) = ctx.voice() {
            voice.attach(gw.writer_tx.clone());
            // Continue reading voice state while a handler is waiting for its join.
            let (tx, mut rx) = tokio::sync::mpsc::channel(256);
            let read = async {
                while let Some(event) = gw.events_rx.recv().await {
                    voice.observe(&event.t, event.d.get());
                    tx.send(Arc::new(event))
                        .await
                        .map_err(|_| anyhow::anyhow!("voice handler queue closed"))?;
                }
                drop(tx);
                Ok::<_, anyhow::Error>(())
            };
            let handle = async {
                while let Some(event) = rx.recv().await {
                    self.router.dispatch(ctx, event).await;
                }
                Ok(())
            };
            tokio::try_join!(read, handle)?;
            return Ok(());
        }
        while let Some(event) = gw.events_rx.recv().await {
            self.router.dispatch(ctx, Arc::new(event)).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn exhausted_budget_refreshes_before_new_identify() {
        let (http,mut requests)=crate::http::tests::mock(vec![(200,"",r#"{"shards":1,"session_start_limit":{"remaining":4,"reset_after":60000,"max_concurrency":1}}"#)]).await;
        let mut client = Client::new("test", crate::models::gateway::GatewayIntents::empty());
        client.ctx = Ctx::new(Arc::new(Context::new(Arc::new(http))));
        let group = Group::new(
            GatewayInfo {
                shards: 1,
                session_start_limit: Limit {
                    remaining: 0,
                    reset_after: 5000,
                    max_concurrency: 1,
                },
            },
            None,
        )
        .unwrap();
        let start = Instant::now();
        group.reserve(&client).await.unwrap();
        let (at, request) = requests.recv().await.unwrap();
        assert!(at - start >= Duration::from_secs(5));
        assert!(request.starts_with("GET /gateway/bot "));
        assert_eq!(group.budget.lock().await.0, 3);
    }

    #[tokio::test]
    async fn count_and_budget() {
        let mut client = Client::new("test", crate::models::gateway::GatewayIntents::empty());
        assert!(client.login_sharded(Some(0)).await.is_err());
        let group = Group::new(
            GatewayInfo {
                shards: 3,
                session_start_limit: Limit {
                    remaining: 2,
                    reset_after: 10000,
                    max_concurrency: 2,
                },
            },
            None,
        )
        .unwrap();
        assert_eq!((group.total, group.buckets.len()), (3, 2));
        group.reserve(&client).await.unwrap();
        assert_eq!(group.budget.lock().await.0, 1);
    }
}
