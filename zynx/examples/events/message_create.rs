use zynx::models::payloads::user::APIUser;
use zynx::prelude::*;

#[event_handler]
pub async fn on_message_create(ctx: Ctx) {
    if !ctx.is_bot()
        && let Err(error) = command(ctx).await
    {
        zynx::log!("ERR", "Command failed: {error}");
    }
}

async fn command(ctx: MessageContext) -> anyhow::Result<()> {
    let reply = match ctx.text() {
        "!ping" => "Pong!".to_owned(),
        "!api" => {
            let bot: APIUser = ctx.http().get("/users/@me").await?;
            format!("Logged in as {}", bot.username)
        }
        "!channel" => match ctx.cache().channel(ctx.channel_id()) {
            Some(channel) => format!(
                "Cached channel: {}",
                channel["name"].as_str().unwrap_or("unnamed")
            ),
            None => "Channel not cached yet.".to_owned(),
        },
        "!shard" => {
            let [id, total] = ctx.shard().unwrap_or([0, 1]);
            format!("Shard {} of {total}", id + 1)
        }
        #[cfg(feature = "voice")]
        "!beep" => {
            tokio::spawn(async move {
                if let Err(error) = beep(&ctx).await {
                    zynx::log!("ERR", "Voice failed: {error}");
                }
            });
            return Ok(());
        }
        _ => return Ok(()),
    };
    ctx.reply(&reply).await?;
    Ok(())
}

#[cfg(feature = "voice")]
async fn beep(ctx: &MessageContext) -> anyhow::Result<()> {
    let Some(guild) = ctx.guild_id() else {
        return Ok(());
    };
    let Some(voice) = ctx.voice() else {
        return Ok(());
    };
    if !ctx
        .cache()
        .channel(ctx.channel_id())
        .is_some_and(|c| c["type"] == 2)
    {
        ctx.reply("Send !beep in a voice channel's text chat.")
            .await?;
        return Ok(());
    }

    let call = voice.join(guild, ctx.channel_id()).await?;
    // 440 Hz tone, 25 raw 20 ms Opus frames at a fixed 24 kbps.
    let tone: &[u8; 25 * 60] = include_bytes!("beep.opus-frames");
    for frame in tone.chunks_exact(60) {
        call.send_opus(frame).await?;
    }
    call.finish().await
}
