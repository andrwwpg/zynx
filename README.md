<p align="center">
  <img src="assets/zynx-banner.png" alt="Zynx" width="960">
</p>

<p align="center">An async Rust library for building Discord bots.</p>

Zynx connects to Discord's Gateway and routes events to typed handlers.

> **Early development:** APIs may change, and Zynx is not recommended for
> production use yet.

## Try the example

You need a stable Rust toolchain and a Discord bot token. From the repository
root:

```sh
cp .env.example .env
# Add your token to .env as DISCORD_TOKEN=...
cargo run -p zynx --example zynx-example --features examples
```

The example replies to `!ping` and requests all Gateway intents. Enable the
privileged intents it needs in the Discord Developer Portal, including
**Message Content Intent**, and grant the bot permission to view and send
messages in the channel. Keep your token private.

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

For a complete runnable setup, see [`zynx/examples`](zynx/examples).

Use typed async event handlers (or the `#[event_handler]` macro), automatic
Gateway reconnect and session resume, and helpers for sending or replying to
messages.

Handlers can read Gateway state with `ctx.cache()` and use the Twilight REST
client through `ctx.http().rest()`. Use `client.login_sharded(None)` for the
recommended shard count. The optional `voice` feature adds Songbird audio.
See the [crate guide](zynx/README.md#rest-and-cache) for setup and examples.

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
