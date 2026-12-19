mod events;

#[cfg(feature = "examples")]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    use dotenvy::dotenv;
    use zynx::client::Client;
    use zynx::models::gateway::GatewayIntents;

    dotenv().ok();
    let token = std::env::var("DISCORD_TOKEN")?;

    let intents = GatewayIntents::GUILDS
        | GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::GUILD_MESSAGE_REACTIONS
        | GatewayIntents::MESSAGE_CONTENT;
    #[cfg(feature = "voice")]
    let intents = intents | GatewayIntents::GUILD_VOICE_STATES;
    let mut client = Client::new(&token, intents);

    client.login_sharded(None).await?;
    Ok(())
}

#[cfg(not(feature = "examples"))]
fn main() {
    eprintln!("This example requires the `examples` feature");
    eprintln!("Usage: cargo run -p zynx --example zynx-example --features examples");
}
