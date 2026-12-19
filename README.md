<p align="center">
  <img src="assets/zynx-banner.png" alt="Zynx" width="960">
</p>

<p align="center">An async Rust library for building Discord bots.</p>

Zynx connects to Discord's Gateway and routes events to typed handlers.

> **Early development:** APIs may change, and Zynx is not recommended for
> production use yet.

## Try the example

Use stable Rust. Enable **Message Content Intent** in the Discord Developer
Portal and grant the bot **View Channel** and **Send Messages**.

```sh
cp .env.example .env
# Add your token to .env as DISCORD_TOKEN=...
cargo run -p zynx --example zynx-example --features examples
```

The [example bot](zynx/examples/zynx-example.rs) starts Discord's recommended
shards with `client.login_sharded(None).await?`. Try these [commands](zynx/examples/events/message_create.rs) in your server.

| Command | What it does | Zynx API |
| --- | --- | --- |
| `!ping` | Replies with Pong! | `ctx.reply("Pong!")` |
| `!api` | Fetches the bot's username over REST | `ctx.http().get("/users/@me")` |
| `!channel` | Reads the channel name from cache | `ctx.cache().channel(ctx.channel_id())` |
| `!shard` | Shows which shard handled the message | `ctx.shard()` |
| `!beep` | Plays a half-second tone | `call.send_opus(frame)` |

`!beep` is part of the repository's built-in voice example. To build that
example locally, enable `voice` and `GatewayIntents::GUILD_VOICE_STATES`, grant
**Connect** and **Speak**, then join a voice channel and send `!beep` in its
text chat. This command builds the example; it is not a setting to toggle while
the bot is running.

```sh
cargo run -p zynx --example zynx-example --features examples,voice
```

For Lavalink in your own bot, select its optional client in your bot project's
`Cargo.toml` dependency instead:

```toml
[dependencies]
zynx = { version = "0.0.4", features = ["lavalink"] }
```

This compiles the Lavalink client into your bot. It does not enable Zynx's
built-in audio transport or add that transport's encryption dependencies.

## Handle a message

Register a handler on a `Client` to respond to Gateway events:

```rust,ignore
client.on_message_create(|ctx, _message| async move {
    if !ctx.is_bot() && ctx.text() == "!ping" {
        if let Err(error) = ctx.reply("Pong!").await {
            eprintln!("Could not reply: {error}");
        }
    }
});
```

See the [crate guide](zynx/README.md) for a minimal bot and more examples.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace --all-targets --all-features
```

Tests use local mocks; they don't need a bot token or a Discord connection.

See the [contribution guide](CONTRIBUTING.md) to get involved. The runtime and
macros are Apache-2.0 licensed; adapted API models retain their MIT license and
upstream attribution. Details are in [NOTICE](NOTICE.md).
