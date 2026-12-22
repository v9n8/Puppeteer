//! Discord message / thread links, strictly, written by hand so `src/lib/discordLink.ts` can
//! follow the exact same rules over `fixtures/link_vectors.json`:
//! `[http[s]://]<host>/channels/<guild>/<channel>[/<message>][/]`, host exactly
//! `discord.com`, `ptb.discord.com`, `canary.discord.com` or `discordapp.com` (ASCII case
//! ignored; no port, no user info), no query, no fragment, no empty segment. Ids are
//! snowflakes: 15–20 digits, no leading zero, at most `u64::MAX`. `/channels/@me/…` is a DM.

/// Hosts a link may name.
pub const HOSTS: [&str; 4] = ["discord.com", "ptb.discord.com", "canary.discord.com", "discordapp.com"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscordLink {
    pub guild: u64,
    pub channel: u64,
    pub message: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// `discord_invalid_link`
    Invalid,
    /// `discord_dm_unsupported`
    Dm,
}

impl LinkError {
    pub fn code(self) -> &'static str {
        match self {
            LinkError::Invalid => super::INVALID_LINK,
            LinkError::Dm => super::DM_UNSUPPORTED,
        }
    }
}

/// A snowflake as written in a link.
pub fn snowflake(s: &str) -> Option<u64> {
    if !(15..=20).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_digit()) || s.starts_with('0') {
        return None;
    }
    s.parse::<u64>().ok()
}

/// The host of a link (lower-cased) when it is one of [`HOSTS`]; the routing check of the Add
/// dialog uses the same rule.
fn split_host(input: &str) -> Option<(&str, &str)> {
    let s = input.trim();
    let lower = s.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &s[8..]
    } else if lower.starts_with("http://") {
        &s[7..]
    } else if s.contains("://") {
        return None;
    } else {
        s
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    HOSTS.iter().any(|h| host.eq_ignore_ascii_case(h)).then(|| (host, &rest[end..]))
}

pub fn parse(input: &str) -> Result<DiscordLink, LinkError> {
    let (_, path) = split_host(input).ok_or(LinkError::Invalid)?;
    if path.contains(['?', '#']) {
        return Err(LinkError::Invalid);
    }
    let path = path.strip_prefix('/').ok_or(LinkError::Invalid)?;
    let path = path.strip_suffix('/').unwrap_or(path);
    let segs: Vec<&str> = path.split('/').collect();
    if segs.iter().any(|s| s.is_empty()) || segs[0] != "channels" || !(3..=4).contains(&segs.len()) {
        return Err(LinkError::Invalid);
    }
    if segs[1] == "@me" {
        return Err(LinkError::Dm);
    }
    let guild = snowflake(segs[1]).ok_or(LinkError::Invalid)?;
    let channel = snowflake(segs[2]).ok_or(LinkError::Invalid)?;
    let message = match segs.get(3) {
        Some(m) => Some(snowflake(m).ok_or(LinkError::Invalid)?),
        None => None,
    };
    Ok(DiscordLink { guild, channel, message })
}

/// The link stored on a thread row.
pub fn canonical(guild: u64, thread: u64) -> String {
    format!("https://discord.com/channels/{guild}/{thread}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn as_json(r: Result<DiscordLink, LinkError>) -> Value {
        match r {
            Ok(l) => json!({
                "ok": true,
                "guild": l.guild.to_string(),
                "channel": l.channel.to_string(),
                "message": l.message.map(|m| m.to_string()),
            }),
            Err(e) => json!({ "ok": false, "code": e.code() }),
        }
    }

    #[test]
    fn link_vectors_match() {
        let vectors: Vec<Value> = serde_json::from_str(include_str!("fixtures/link_vectors.json")).unwrap();
        assert!(vectors.len() >= 30);
        for v in vectors {
            let input = v["input"].as_str().unwrap();
            assert_eq!(as_json(parse(input)), v["expect"], "{input}");
        }
    }

    #[test]
    fn canonical_uses_discord_com() {
        let l = parse("https://PTB.discordapp.com/channels/123456789012345678/223456789012345678/323456789012345678")
            .err();
        assert_eq!(l, Some(LinkError::Invalid), "ptb is only a discord.com subdomain");
        let l = parse("http://canary.discord.com/channels/123456789012345678/223456789012345678").unwrap();
        assert_eq!(canonical(l.guild, l.channel), "https://discord.com/channels/123456789012345678/223456789012345678");
    }
}
