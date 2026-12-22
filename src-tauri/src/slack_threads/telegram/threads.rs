//! Reply chains and forum topics of a Telegram chat. Pure, over a small
//! [`Node`] so any Telegram input (an export, a bot's buffer) can use it.
//!
//! - A chain is a root plus every direct and indirect reply to it.
//! - A reply whose parent is not a thread message (missing from the file, or a
//!   service message such as "topic created") is a root itself.
//! - Service messages are never thread messages; a `topic_created` one names a
//!   forum topic, and the chains whose root replies to it belong to that topic.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub id: i64,
    pub reply_to: Option<i64>,
    /// Unix seconds.
    pub date: i64,
    pub service: bool,
    /// A service message that created a forum topic (its id is the topic id).
    pub topic_start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub root: i64,
    /// Forum topic of the root (`None`: not in a topic, or "General").
    pub topic: Option<i64>,
    /// Root first, then the replies by `(date, id)`.
    pub ids: Vec<i64>,
}

/// `"<date>.<id padded to 10 digits>"`: string order equals `(date, id)` order,
/// and the job's `ts_key` keeps same-second messages in id order.
pub fn ts_of(date: i64, id: i64) -> String {
    format!("{date}.{id:010}")
}

/// Root of every thread message (service messages have none).
fn roots(nodes: &[Node]) -> HashMap<i64, i64> {
    let by_id: HashMap<i64, &Node> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut root_of: HashMap<i64, i64> = HashMap::with_capacity(nodes.len());
    for n in nodes.iter().filter(|n| !n.service) {
        if root_of.contains_key(&n.id) {
            continue;
        }
        // Walk up until a parent is not a thread message (or a loop shows up).
        let mut path = vec![n.id];
        let mut seen = HashSet::from([n.id]);
        let mut cur = n;
        let root = loop {
            if let Some(r) = root_of.get(&cur.id) {
                break *r;
            }
            let parent = cur.reply_to.and_then(|p| by_id.get(&p)).filter(|p| !p.service);
            match parent {
                Some(p) if seen.insert(p.id) => {
                    path.push(p.id);
                    cur = p;
                }
                // A loop in broken data: the message where it closes is the root.
                _ => break cur.id,
            }
        };
        for id in path {
            root_of.insert(id, root);
        }
    }
    root_of
}

/// Topic id of a root: the `topic_created` message it replies to.
fn topic_of(root: &Node, by_id: &HashMap<i64, &Node>) -> Option<i64> {
    root.reply_to
        .and_then(|p| by_id.get(&p))
        .filter(|p| p.topic_start)
        .map(|p| p.id)
}

fn sort_key(by_id: &HashMap<i64, &Node>, id: i64) -> (i64, i64) {
    (by_id.get(&id).map_or(0, |n| n.date), id)
}

/// Every chain (single messages included), ordered by root `(date, id)`.
pub fn chains(nodes: &[Node]) -> Vec<Chain> {
    let by_id: HashMap<i64, &Node> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut members: HashMap<i64, Vec<i64>> = HashMap::new();
    for (id, root) in roots(nodes) {
        if id != root {
            members.entry(root).or_default().push(id);
        } else {
            members.entry(root).or_default();
        }
    }
    let mut out: Vec<Chain> = members
        .into_iter()
        .map(|(root, mut replies)| {
            replies.sort_by_key(|id| sort_key(&by_id, *id));
            let mut ids = Vec::with_capacity(replies.len() + 1);
            ids.push(root);
            ids.extend(replies);
            Chain {
                root,
                topic: by_id.get(&root).and_then(|n| topic_of(n, &by_id)),
                ids,
            }
        })
        .collect();
    out.sort_by_key(|c| sort_key(&by_id, c.root));
    out
}

/// Forum topics `(id, …)` whose `topic_created` message is in `nodes`.
pub fn topics(nodes: &[Node]) -> Vec<i64> {
    nodes.iter().filter(|n| n.topic_start).map(|n| n.id).collect()
}

/// Every thread message of `topic`, by `(date, id)`.
pub fn whole_topic(nodes: &[Node], topic: i64) -> Vec<i64> {
    let by_id: HashMap<i64, &Node> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut ids: Vec<i64> = chains(nodes)
        .into_iter()
        .filter(|c| c.topic == Some(topic))
        .flat_map(|c| c.ids)
        .collect();
    ids.sort_by_key(|id| sort_key(&by_id, *id));
    ids
}
