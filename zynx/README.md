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
guilds, channels (including threads) and up to 1,000 recent messages.
A cache miss can mean the bot hasn't received the relevant Gateway event.
Guild metadata excludes nested channel, thread, member, presence and voice lists.

## Shards and voice

Use `client.login_sharded(None).await?` for Discord's recommended shard
count or `Some(1)` for a single shard. The group shares Discord's session
start budget and spaces IDENTIFY calls by concurrency bucket. Run one
group per token. Handlers run in order per shard and can overlap across
shards. Use `ctx.shard()` to read the shard ID and total count.

Enable the `voice` Cargo feature and `GatewayIntents::GUILD_VOICE_STATES`
with sharded login. Grant the bot Connect and Speak permissions.
Join from the target guild's shard. Send one pre-encoded 20 ms Opus frame
at a time at 48 kHz. Keep long playback tasks outside handlers.
Zynx handles the voice WebSocket, UDP discovery, pacing and RTP transport.
The optional `davey` and `chacha20poly1305` crates handle encryption.
Sending requires DAVE v1 and XChaCha20-Poly1305 RTP-size mode.
Voice is send-only. Drop the call and rejoin after voice server changes.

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
