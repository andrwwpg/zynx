//! Client-local snapshots of Gateway state.
use crate::models::gateway::GatewayDispatchEvents as Event;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::RwLock,
};

const MAX_MESSAGES: usize = 1_000;

#[derive(Default)]
struct State {
    guilds: HashMap<String, Value>,
    channels: HashMap<String, Value>,
    messages: HashMap<String, Value>,
    message_order: VecDeque<String>,
    members: HashMap<(String, String), Value>,
    roles: HashMap<(String, String), Value>,
    voice_states: HashMap<(String, String), Value>,
}

/// Gateway snapshots for guilds, channels, threads, members, roles, voice states
/// and the latest 1,000 messages across the client.
#[derive(Default)]
pub struct Cache(RwLock<State>);

fn merge(target: &mut Value, patch: Value) {
    if let (Some(old), Value::Object(fields)) = (target.as_object_mut(), patch) {
        old.extend(fields);
    }
}

fn update_associated_state(state: &mut State, event: &Event, data: &Value) -> bool {
    use Event::*;
    match event {
        GuildMemberAdd | GuildMemberUpdate => {
            let (Some(guild_id), Some(user_id)) =
                (data["guild_id"].as_str(), data["user"]["id"].as_str())
            else {
                return true;
            };
            let key = (guild_id.to_owned(), user_id.to_owned());
            if *event == GuildMemberUpdate {
                merge(
                    state
                        .members
                        .entry(key)
                        .or_insert_with(|| serde_json::json!({})),
                    data.clone(),
                );
            } else {
                state.members.insert(key, data.clone());
            }
            true
        }
        GuildMemberRemove | GuildBanAdd => {
            if let (Some(guild_id), Some(user_id)) =
                (data["guild_id"].as_str(), data["user"]["id"].as_str())
            {
                state
                    .members
                    .remove(&(guild_id.to_owned(), user_id.to_owned()));
                state
                    .voice_states
                    .remove(&(guild_id.to_owned(), user_id.to_owned()));
            }
            true
        }
        GuildMembersChunk => {
            if let (Some(guild_id), Some(members)) =
                (data["guild_id"].as_str(), data["members"].as_array())
            {
                for member in members {
                    if let Some(user_id) = member["user"]["id"].as_str() {
                        state
                            .members
                            .insert((guild_id.to_owned(), user_id.to_owned()), member.clone());
                    }
                }
            }
            true
        }
        GuildRoleCreate | GuildRoleUpdate => {
            if let (Some(guild_id), Some(role_id)) =
                (data["guild_id"].as_str(), data["role"]["id"].as_str())
            {
                let key = (guild_id.to_owned(), role_id.to_owned());
                if *event == GuildRoleUpdate {
                    merge(
                        state
                            .roles
                            .entry(key)
                            .or_insert_with(|| serde_json::json!({})),
                        data["role"].clone(),
                    );
                } else {
                    state.roles.insert(key, data["role"].clone());
                }
            }
            true
        }
        GuildRoleDelete => {
            if let (Some(guild_id), Some(role_id)) =
                (data["guild_id"].as_str(), data["role_id"].as_str())
            {
                state
                    .roles
                    .remove(&(guild_id.to_owned(), role_id.to_owned()));
            }
            true
        }
        GuildEmojisUpdate | GuildStickersUpdate => {
            if let Some(guild) = data["guild_id"].as_str()
                && let Some(guild) = state.guilds.get_mut(guild)
            {
                let field = if *event == GuildEmojisUpdate {
                    "emojis"
                } else {
                    "stickers"
                };
                guild[field] = data[field].clone();
            }
            true
        }
        VoiceStateUpdate => {
            if let (Some(guild_id), Some(user_id)) =
                (data["guild_id"].as_str(), data["user_id"].as_str())
            {
                let key = (guild_id.to_owned(), user_id.to_owned());
                if data["channel_id"].is_null() {
                    state.voice_states.remove(&key);
                } else {
                    state.voice_states.insert(key, data.clone());
                }
            }
            true
        }
        _ => false,
    }
}

impl State {
    fn prune_message_order(&mut self) {
        let order = std::mem::take(&mut self.message_order);
        self.message_order = order
            .into_iter()
            .filter(|message_id| self.messages.contains_key(message_id))
            .collect();
    }

    fn remove_channel(&mut self, id: &str) {
        let removed = self
            .channels
            .iter()
            .filter(|(channel_id, channel)| {
                channel_id.as_str() == id || channel["parent_id"].as_str() == Some(id)
            })
            .map(|(channel_id, _)| channel_id.clone())
            .collect::<HashSet<_>>();
        self.channels
            .retain(|channel_id, _| !removed.contains(channel_id));
        self.messages.retain(|_, message| {
            message["channel_id"]
                .as_str()
                .is_none_or(|channel_id| !removed.contains(channel_id))
        });
        self.prune_message_order();
    }

    fn remove_guild(&mut self, id: &str) {
        self.guilds.remove(id);
        self.channels.retain(|_, c| c["guild_id"] != id);
        self.messages.retain(|_, message| message["guild_id"] != id);
        self.members.retain(|(guild, _), _| guild != id);
        self.roles.retain(|(guild, _), _| guild != id);
        self.voice_states.retain(|(guild, _), _| guild != id);
        self.prune_message_order();
    }

    fn remove_message(&mut self, id: &str) {
        self.messages.remove(id);
        self.message_order.retain(|message_id| message_id != id);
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
        self.0.read().unwrap().messages.get(id).cloned()
    }

    pub fn member(&self, guild_id: &str, user_id: &str) -> Option<Value> {
        self.0
            .read()
            .unwrap()
            .members
            .get(&(guild_id.to_owned(), user_id.to_owned()))
            .cloned()
    }

    pub fn role(&self, guild_id: &str, role_id: &str) -> Option<Value> {
        self.0
            .read()
            .unwrap()
            .roles
            .get(&(guild_id.to_owned(), role_id.to_owned()))
            .cloned()
    }

    pub fn voice_state(&self, guild_id: &str, user_id: &str) -> Option<Value> {
        self.0
            .read()
            .unwrap()
            .voice_states
            .get(&(guild_id.to_owned(), user_id.to_owned()))
            .cloned()
    }

    /// Messages cached for a channel, oldest first.
    pub fn messages_in(&self, channel_id: &str) -> Vec<Value> {
        let state = self.0.read().unwrap();
        state
            .message_order
            .iter()
            .filter_map(|id| state.messages.get(id))
            .filter(|message| message["channel_id"] == channel_id)
            .cloned()
            .collect()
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
                | ThreadListSync
                | MessageCreate
                | MessageUpdate
                | MessageDelete
                | MessageDeleteBulk
                | GuildBanAdd
                | GuildMemberAdd
                | GuildMemberRemove
                | GuildMemberUpdate
                | GuildMembersChunk
                | GuildRoleCreate
                | GuildRoleUpdate
                | GuildRoleDelete
                | GuildEmojisUpdate
                | GuildStickersUpdate
                | VoiceStateUpdate
        ) {
            return;
        }
        let Ok(mut data) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        let mut state = self.0.write().unwrap();
        if update_associated_state(&mut state, event, &data) {
            return;
        }
        if *event == ThreadListSync {
            let Some(guild_id) = data["guild_id"].as_str() else {
                return;
            };
            let channel_ids = data["channel_ids"].as_array();
            let removed = state
                .channels
                .iter()
                .filter(|(_, channel)| {
                    channel["guild_id"].as_str() == Some(guild_id)
                        && channel["thread_metadata"].is_object()
                        && channel_ids.is_none_or(|ids| {
                            channel["parent_id"].as_str().is_none_or(|parent_id| {
                                ids.iter().any(|id| id.as_str() == Some(parent_id))
                            })
                        })
                })
                .map(|(id, _)| id.clone())
                .collect::<HashSet<_>>();
            state
                .channels
                .retain(|channel_id, _| !removed.contains(channel_id));
            state.messages.retain(|_, message| {
                message["channel_id"]
                    .as_str()
                    .is_none_or(|channel_id| !removed.contains(channel_id))
            });
            if let Some(threads) = data["threads"].as_array() {
                for mut thread in threads.iter().cloned() {
                    if let Some(thread_id) = thread["id"].as_str().map(str::to_owned) {
                        thread["guild_id"] = guild_id.into();
                        state.channels.insert(thread_id, thread);
                    }
                }
            }
            state.prune_message_order();
            return;
        }
        if *event == MessageDeleteBulk {
            if let Some(ids) = data["ids"].as_array() {
                for id in ids.iter().filter_map(Value::as_str) {
                    state.messages.remove(id);
                }
                state.prune_message_order();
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
                if let Some(Value::Array(roles)) = data.as_object_mut().unwrap().remove("roles") {
                    for role in roles {
                        if let Some(role_id) = role["id"].as_str() {
                            state.roles.insert((id.clone(), role_id.to_owned()), role);
                        }
                    }
                }
                if let Some(Value::Array(members)) = data.as_object_mut().unwrap().remove("members")
                {
                    for member in members {
                        if let Some(user_id) = member["user"]["id"].as_str() {
                            state
                                .members
                                .insert((id.clone(), user_id.to_owned()), member);
                        }
                    }
                }
                if let Some(Value::Array(voice_states)) =
                    data.as_object_mut().unwrap().remove("voice_states")
                {
                    for voice_state in voice_states {
                        if let Some(user_id) = voice_state["user_id"].as_str() {
                            state
                                .voice_states
                                .insert((id.clone(), user_id.to_owned()), voice_state);
                        }
                    }
                }
                data.as_object_mut().unwrap().remove("presences");
                state.guilds.insert(id, data);
            }
            GuildUpdate => merge(
                state
                    .guilds
                    .entry(id)
                    .or_insert_with(|| serde_json::json!({})),
                data,
            ),
            GuildDelete => {
                if data["unavailable"] == true {
                    if let Some(guild) = state.guilds.get_mut(&id) {
                        guild["unavailable"] = true.into();
                    }
                } else {
                    state.remove_guild(&id);
                }
            }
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
                if state.messages.contains_key(&id) {
                    state.message_order.retain(|message_id| message_id != &id);
                } else if state.messages.len() >= MAX_MESSAGES
                    && let Some(oldest) = state.message_order.pop_front()
                {
                    state.messages.remove(&oldest);
                }
                state.message_order.push_back(id.clone());
                state.messages.insert(id, data);
            }
            MessageUpdate => {
                if let Some(message) = state.messages.get_mut(&id) {
                    merge(message, data)
                }
            }
            MessageDelete => state.remove_message(&id),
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

#[test]
fn unavailable_guild_keeps_snapshots_until_it_is_removed() {
    let cache = Cache::default();
    cache.update(
        &Event::GuildCreate,
        r#"{"id":"7","channels":[{"id":"2","name":"general"}]}"#,
    );
    cache.update(&Event::GuildDelete, r#"{"id":"7","unavailable":true}"#);
    assert_eq!(cache.channel("2").unwrap()["name"], "general");
    assert_eq!(cache.guild("7").unwrap()["unavailable"], true);

    cache.update(&Event::GuildDelete, r#"{"id":"7","unavailable":false}"#);
    assert!(cache.guild("7").is_none());
    assert!(cache.channel("2").is_none());
}

#[test]
fn messages_are_indexed_ordered_and_bounded() {
    let cache = Cache::default();
    for id in 0..=MAX_MESSAGES {
        cache.update(
            &Event::MessageCreate,
            &format!(r#"{{"id":"{id}","channel_id":"{}"}}"#, id % 2),
        );
    }
    assert!(cache.message("0").is_none());
    assert_eq!(cache.messages_in("0").first().unwrap()["id"], "2");
    assert_eq!(cache.messages_in("0").last().unwrap()["id"], "1000");

    cache.update(&Event::MessageDeleteBulk, r#"{"ids":["2","4"]}"#);
    assert!(cache.message("2").is_none());
    assert!(cache.message("4").is_none());
    assert_eq!(cache.messages_in("0").first().unwrap()["id"], "6");
}

#[test]
fn member_role_and_voice_snapshots_follow_gateway_events() {
    let cache = Cache::default();
    cache.update(
        &Event::GuildCreate,
        r#"{"id":"7","roles":[{"id":"8","name":"member"}]}"#,
    );
    cache.update(
        &Event::GuildMemberAdd,
        r#"{"guild_id":"7","user":{"id":"9","username":"Ada"},"roles":[]}"#,
    );
    cache.update(
        &Event::GuildMemberUpdate,
        r#"{"guild_id":"7","user":{"id":"9","username":"Ada"},"nick":"A"}"#,
    );
    assert_eq!(cache.member("7", "9").unwrap()["nick"], "A");
    assert_eq!(cache.role("7", "8").unwrap()["name"], "member");

    cache.update(
        &Event::VoiceStateUpdate,
        r#"{"guild_id":"7","user_id":"9","channel_id":"10","session_id":"x"}"#,
    );
    assert_eq!(cache.voice_state("7", "9").unwrap()["channel_id"], "10");
    cache.update(
        &Event::VoiceStateUpdate,
        r#"{"guild_id":"7","user_id":"9","channel_id":null,"session_id":"x"}"#,
    );
    assert!(cache.voice_state("7", "9").is_none());

    cache.update(
        &Event::GuildBanAdd,
        r#"{"guild_id":"7","user":{"id":"9","username":"Ada"}}"#,
    );
    cache.update(&Event::GuildRoleDelete, r#"{"guild_id":"7","role_id":"8"}"#);
    assert!(cache.member("7", "9").is_none());
    assert!(cache.role("7", "8").is_none());
}

#[test]
fn thread_resync_and_parent_deletion_remove_stale_threads_and_messages() {
    let cache = Cache::default();
    cache.update(
        &Event::GuildCreate,
        r#"{"id":"7","channels":[{"id":"2","name":"general"}],"threads":[{"id":"3","parent_id":"2","thread_metadata":{}},{"id":"4","parent_id":"5","thread_metadata":{}}]}"#,
    );
    cache.update(
        &Event::MessageCreate,
        r#"{"id":"10","channel_id":"3","guild_id":"7"}"#,
    );
    cache.update(
        &Event::ThreadListSync,
        r#"{"guild_id":"7","channel_ids":["2"],"threads":[{"id":"6","parent_id":"2","thread_metadata":{}}]}"#,
    );
    assert!(cache.channel("3").is_none());
    assert!(cache.message("10").is_none());
    assert!(cache.channel("6").is_some());
    assert!(cache.channel("4").is_some());

    cache.update(&Event::ChannelDelete, r#"{"id":"5","guild_id":"7"}"#);
    assert!(cache.channel("4").is_none());
}
