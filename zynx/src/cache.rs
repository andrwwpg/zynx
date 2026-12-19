//! Client-local snapshots of Gateway state.
use crate::models::gateway::GatewayDispatchEvents as Event;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::RwLock,
};

#[derive(Default)]
struct State {
    guilds: HashMap<String, Value>,
    channels: HashMap<String, Value>,
    messages: VecDeque<Value>,
}

/// Guild metadata, channels, threads and the last 1,000 messages per client.
#[derive(Default)]
pub struct Cache(RwLock<State>);

fn merge(target: &mut Value, patch: Value) {
    if let (Some(old), Value::Object(fields)) = (target.as_object_mut(), patch) {
        old.extend(fields);
    }
}

impl State {
    fn remove_channel(&mut self, id: &str) {
        self.channels.remove(id);
        self.messages.retain(|m| m["channel_id"] != id);
    }

    fn remove_guild(&mut self, id: &str) {
        self.guilds.remove(id);
        self.channels.retain(|_, c| c["guild_id"] != id);
        self.messages.retain(|m| m["guild_id"] != id);
    }
}

impl Cache {
    pub fn channel(&self, id: &str) -> Option<Value> {
        self.0.read().unwrap().channels.get(id).cloned()
    }
    pub fn guild(&self, id: &str) -> Option<Value> {
        self.0.read().unwrap().guilds.get(id).cloned()
    }
    pub fn message(&self, id: &str) -> Option<Value> {
        self.0
            .read()
            .unwrap()
            .messages
            .iter()
            .find(|m| m["id"] == id)
            .cloned()
    }

    pub(crate) fn update(&self, event: &Event, raw: &str) {
        use Event::*;
        if !matches!(
            event,
            GuildCreate
                | GuildDelete
                | GuildUpdate
                | ChannelCreate
                | ChannelUpdate
                | ChannelDelete
                | ThreadCreate
                | ThreadUpdate
                | ThreadDelete
                | MessageCreate
                | MessageUpdate
                | MessageDelete
                | MessageDeleteBulk
        ) {
            return;
        }
        let Ok(mut data) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        let mut state = self.0.write().unwrap();
        if *event == MessageDeleteBulk {
            if let Some(ids) = data["ids"].as_array() {
                state.messages.retain(|m| !ids.contains(&m["id"]));
            }
            return;
        }
        let Some(id) = data["id"].as_str().map(str::to_owned) else {
            return;
        };
        match event {
            GuildCreate => {
                state.remove_guild(&id);
                for key in ["channels", "threads"] {
                    if let Some(Value::Array(entries)) = data.as_object_mut().unwrap().remove(key) {
                        for mut c in entries {
                            if let Some(cid) = c["id"].as_str().map(str::to_owned) {
                                c["guild_id"] = Value::String(id.clone());
                                state.channels.insert(cid, c);
                            }
                        }
                    }
                }
                // Avoid keeping stale member lists and voice state in guild metadata.
                for field in ["members", "voice_states", "presences"] {
                    data.as_object_mut().unwrap().remove(field);
                }
                state.guilds.insert(id, data);
            }
            GuildUpdate => merge(
                state
                    .guilds
                    .entry(id)
                    .or_insert_with(|| serde_json::json!({})),
                data,
            ),
            GuildDelete => state.remove_guild(&id),
            ChannelCreate | ThreadCreate => {
                state.channels.insert(id, data);
            }
            ChannelUpdate | ThreadUpdate => merge(
                state
                    .channels
                    .entry(id)
                    .or_insert_with(|| serde_json::json!({})),
                data,
            ),
            ChannelDelete | ThreadDelete => state.remove_channel(&id),
            MessageCreate => {
                state.messages.retain(|m| m["id"] != id);
                if state.messages.len() == 1000 {
                    state.messages.pop_front();
                }
                state.messages.push_back(data);
            }
            MessageUpdate => {
                if let Some(m) = state.messages.iter_mut().find(|m| m["id"] == id) {
                    merge(m, data)
                }
            }
            MessageDelete => state.messages.retain(|m| m["id"] != id),
            _ => {}
        }
    }
}

#[test]
fn guild_snapshot_patch_and_eviction() {
    let cache = Cache::default();
    cache.update(
        &Event::GuildCreate,
        r#"{"id":"7","channels":[{"id":"2","name":"old"}]}"#,
    );
    cache.update(&Event::ChannelUpdate, r#"{"id":"2","name":"new"}"#);
    assert_eq!(cache.channel("2").unwrap()["name"], "new");
    cache.update(
        &Event::MessageCreate,
        r#"{"id":"1","guild_id":"7","channel_id":"2"}"#,
    );
    cache.update(&Event::MessageUpdate, r#"{"id":"1","content":"edited"}"#);
    assert_eq!(cache.message("1").unwrap()["channel_id"], "2");
    cache.update(&Event::GuildDelete, r#"{"id":"7"}"#);
    assert!(cache.channel("2").is_none() && cache.message("1").is_none());
}
