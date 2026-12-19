<p align="center">
  <img src="https://raw.githubusercontent.com/andrewdotdev/zynx/master/assets/zynx.png" alt="Zynx logo" width="180">
</p>

> **Warning:**
> This is an early development release. APIs may change,
> and the project is not yet recommended for production use.

## Run from source

Install the current stable Rust toolchain, then run these commands from the
workspace root:

```sh
cp .env.example .env
# Set DISCORD_TOKEN in .env to your bot token.
cargo run -p zynx --example zynx-example --features examples
```

Enable **Message Content Intent** and grant **View Channel** and **Send Messages**.
Try `!ping` for replies, `!api` for REST, `!channel` for cache and `!shard` for
the current shard. See the [command handlers](https://github.com/andrwwpg/zynx/blob/master/zynx/examples/events/message_create.rs).

For voice, grant **Connect** and **Speak** and run the command below.
Send `!beep` in a voice channel's text chat to hear a half-second tone.

```sh
cargo run -p zynx --example zynx-example --features examples,voice
```

The workspace uses Rust edition 2024. CI tests current stable Rust; an older
minimum supported Rust version is not currently guaranteed.

## Minimal bot

For a separate project, depend on this checkout and Tokio:

```toml
[dependencies]
zynx = { path = "../zynx/zynx" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Adjust the path to the runtime crate in your local checkout. The example below
reads `DISCORD_TOKEN` from the process environment; the bundled example also
loads it from `.env`.

```rust,no_run
use zynx::{client::Client, models::gateway::GatewayIntents};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("DISCORD_TOKEN")?;
    let intents = GatewayIntents::GUILDS
        | GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT;
    let mut client = Client::new(token, intents);
    client.on_message_create(|ctx, _message| async move {
        if !ctx.is_bot() && ctx.text() == "!ping" {
            if let Err(error) = ctx.reply("Pong!").await {
                eprintln!("Could not reply: {error}");
            }
        }
    });
    client.login().await?;
    Ok(())
}
```

You can alternatively register free async functions with the re-exported macro.
Parameter types must be explicit; no direct `inventory` or `serde_json` dependency
is needed to use the macro:

```rust
use zynx::prelude::*;

#[event_handler]
async fn on_ready(ctx: Ctx) {
    println!("Logged in as {}", ctx.user().username);
}
```

## REST and cache

Zynx shares one HTTP client and one in-memory cache across a client's shards.
The message helpers and custom API v10 requests share cooldowns. Use
`get::<T>` to decode JSON into a Zynx model, `request` for JSON with any
HTTP method, or `execute` for custom headers, multipart uploads and raw responses.
Use paths relative to the API root. The client supplies bot authorization.

```rust,no_run
use zynx::{http::Method, prelude::Ctx};

async fn announce(ctx: Ctx, channel: &str) -> anyhow::Result<()> {
    if ctx.cache().channel(channel).is_some() {
        let path = format!("/channels/{channel}/messages");
        let body = serde_json::json!({"content": "Online"});
        ctx.http().request(Method::POST, &path, Some(&body)).await?;
    }
    Ok(())
}
```

The cache updates before handlers run. Lookups return JSON snapshots for
guilds, channels and threads, members, roles, voice states and the latest
1,000 messages across the client. Message lookups use an ID index; use
`messages_in(channel_id)` for a channel's cached history. A cache miss can
mean the bot hasn't received the relevant Gateway event or intent.
Guild snapshots omit nested channels, threads, members, roles, voice states
and presences; use the matching lookup for those.

## Shards and voice

Use `client.login_sharded(None).await?` for Discord's recommended shard
count or `Some(1)` for a single shard. The group shares Discord's session
start budget and spaces IDENTIFY calls by concurrency bucket. Run one
group per token. Handlers run in order per shard and can overlap across
shards. Use `ctx.shard()` to read the shard ID and total count.

Enable the `voice` Cargo feature and `GatewayIntents::GUILD_VOICE_STATES`.
Grant the bot Connect and Speak permissions. Voice works with `login()` or
`login_sharded()`; with sharding, join from the shard that owns the guild.
The built-in connection sends pre-encoded 20 ms Opus frames at 48 kHz. It
handles Discord's voice connection, pacing and encryption, but does not decode
audio files or URLs.

```rust,no_run
# #[cfg(feature = "voice")]
async fn play(ctx: zynx::prelude::Ctx, guild: &str, channel: &str,
              frames: Vec<Vec<u8>>) -> anyhow::Result<()> {
    let voice = ctx.voice().ok_or_else(|| anyhow::anyhow!("voice disabled"))?;
    let call = voice.join(guild, channel).await?;
    for frame in frames {
        call.send_opus(&frame).await?;
    }
    call.finish().await
}
```

### Use Lavalink

To compile the optional Lavalink v4 client into your bot, enable `lavalink` on
the Zynx dependency in your bot project's `Cargo.toml`:

```toml
[dependencies]
zynx = { version = "0.0.4", features = ["lavalink"] }
```

This is a build-time dependency feature, not a runtime switch. Without it, the
Lavalink module is not compiled. It searches tracks, controls playback, forwards
Discord voice data, reports player events and automatically resumes the
Lavalink session after a dropped connection. It does not enable Zynx's built-in
audio transport or pull in its encryption dependencies.

Connect once and pass the bot's ID, not a user or guild ID:

```rust,no_run
#[cfg(feature = "lavalink")]
use anyhow::Context;
#[cfg(feature = "lavalink")]
use zynx::lavalink::{LavalinkClient, LavalinkConfig, TrackLoadResult};

#[cfg(feature = "lavalink")]
async fn play_song(
    node: &LavalinkClient,
    guild_id: &str,
    query: &str,
) -> anyhow::Result<()> {
    let TrackLoadResult::Search(tracks) = node.load_tracks(query).await? else {
        anyhow::bail!("Lavalink did not return search results");
    };
    let track = tracks.first().context("no matching tracks")?;
    node.play(guild_id, track).await?;
    Ok(())
}
```

Register both voice event handlers and forward them to the node. Zynx pairs the
events in either order and ignores voice states for other users:

```rust,ignore
use zynx::lavalink::{LavalinkClient, LavalinkConfig};

let node = std::sync::Arc::new(
    LavalinkClient::connect(LavalinkConfig::new(
        "http://localhost:2333",
        lavalink_password,
        bot_user_id,
    ))
    .await?,
);

client.on_voice_state_update({
    let node = node.clone();
    move |_, state| {
        let node = node.clone();
        async move {
            if let Err(error) = node.voice_state_update(&state).await {
                zynx::log!("ERR", "Lavalink voice update failed: {error}");
            }
        }
    }
});
client.on_voice_server_update({
    let node = node.clone();
    move |_, update| {
        let node = node.clone();
        async move {
            if let Err(error) = node.voice_server_update(&update).await {
                zynx::log!("ERR", "Lavalink voice update failed: {error}");
            }
        }
    }
});
```

In the play command, use `ctx.voice()?.join_channel(guild_id, channel_id)`
before calling `play_song`. The voice-state callbacks deliver the session,
channel, endpoint and token needed by Lavalink. `next_event()` receives
track-start/end, player updates, statistics and reconnect events. Player
controls include `play`, `play_if_idle`, `stop`, `set_paused`, `seek`,
`set_end_time`, `set_volume`, `set_filters`, `update_player`, `player`,
`players` and `destroy_player`. The client also provides track decoding,
session updates, node info/version/stats and route-planner operations.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace --all-targets
cargo test --workspace --all-targets --all-features
cargo test --workspace --doc --all-features
RUSTDOCFLAGS="-D rustdoc::broken_intra_doc_links -D rustdoc::invalid_html_tags -D rustdoc::bare_urls" cargo doc --workspace --no-deps --all-features
```

Tests use in-memory WebSockets and local mock HTTP servers; no bot token or
Discord connection is required. The crate README examples are compiled as
documentation tests.

See the repository's [contribution guide](https://github.com/andrewdotdev/zynx/blob/master/CONTRIBUTING.md).
The runtime and macros use Apache-2.0; the adapted API models retain their MIT
license and upstream attribution. See [NOTICE](https://github.com/andrewdotdev/zynx/blob/master/NOTICE.md).
