//! Steam user discovery and Deadlock tracker profile links.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kv_parser::{KeyValuesObject, KeyValuesValue, ParseOptions, Parser};
use serde::{Deserialize, Serialize};
use steamlocate::SteamDir;

use crate::platform;

/// Offset between a 32-bit Steam account id (`SteamID3`) and a 64-bit `SteamID64`
/// for individual public accounts (`[U:1:<account_id>]`).
pub const STEAM_ID64_BASE: u64 = 76_561_197_960_265_728;

const DEADLOCK_APP_DIR: &str = "1422450";
const MAX_LOGINUSERS_BYTES: u64 = 1024 * 1024;

/// A local Steam account discovered on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamAccount {
    pub account_id: u32,
    pub persona_name: String,
    pub account_name: String,
    pub most_recent: bool,
    pub auto_login: bool,
    pub timestamp: u64,
}

impl SteamAccount {
    /// Human-readable label for Settings pickers and status lines.
    #[must_use]
    pub fn display_label(&self) -> String {
        let name = if !self.persona_name.trim().is_empty() {
            self.persona_name.trim()
        } else if !self.account_name.trim().is_empty() {
            self.account_name.trim()
        } else {
            return self.account_id.to_string();
        };
        format!("{name} ({})", self.account_id)
    }
}

/// Supported external Deadlock player profile trackers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackerSite {
    DeadlockLabs,
    Deadchaps,
    Statlocker,
    DeadlockApi,
}

impl TrackerSite {
    pub const ALL: [Self; 4] = [
        Self::DeadlockLabs,
        Self::Deadchaps,
        Self::Statlocker,
        Self::DeadlockApi,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::DeadlockLabs => "deadlocklabs",
            Self::Deadchaps => "deadchaps",
            Self::Statlocker => "statlocker",
            Self::DeadlockApi => "deadlock-api",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::DeadlockLabs => "Deadlock Labs",
            Self::Deadchaps => "Deadchaps",
            Self::Statlocker => "Statlocker",
            Self::DeadlockApi => "Deadlock API",
        }
    }

    #[must_use]
    pub const fn host(self) -> &'static str {
        match self {
            Self::DeadlockLabs => "deadlocklabs.gg",
            Self::Deadchaps => "deadchaps.gg",
            Self::Statlocker => "statlocker.gg",
            Self::DeadlockApi => "deadlock-api.com",
        }
    }

    /// Button label shown on a Discord Rich Presence profile card.
    #[must_use]
    pub const fn rpc_button_label(self) -> &'static str {
        match self {
            Self::DeadlockLabs => "View on Deadlock Labs",
            Self::Deadchaps => "View on Deadchaps",
            Self::Statlocker => "View on Statlocker",
            Self::DeadlockApi => "View on Deadlock API",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|site| site.id() == id)
    }

    /// Build the profile URL for `account_id`, or `None` when `account_id == 0`.
    #[must_use]
    pub fn profile_url(self, account_id: u32) -> Option<String> {
        if account_id == 0 {
            return None;
        }
        Some(match self {
            Self::DeadlockLabs => format!("https://deadlocklabs.gg/player/{account_id}/"),
            Self::Deadchaps => format!("https://www.deadchaps.gg/player/{account_id}"),
            Self::Statlocker => format!("https://statlocker.gg/profile/{account_id}"),
            Self::DeadlockApi => format!("https://deadlock-api.com/tracker/players/{account_id}"),
        })
    }
}

/// Parse a Steam account identifier (`SteamID3` integer, `[U:1:<id>]`, `U:1:<id>`,
/// or individual `SteamID64`) into its non-zero 32-bit `account_id`.
#[must_use]
pub fn parse_account_id(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(inner) = strip_steam3_wrapper(trimmed) {
        return parse_nonzero_u32(inner);
    }

    if let Some(id32) = parse_nonzero_u32(trimmed) {
        return Some(id32);
    }

    if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id64 = trimmed.parse::<u64>().ok()?;
    let delta = id64.checked_sub(STEAM_ID64_BASE)?;
    let id32 = u32::try_from(delta).ok()?;
    (id32 > 0).then_some(id32)
}

fn strip_steam3_wrapper(raw: &str) -> Option<&str> {
    let body = raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw);
    let prefix = body.get(..4)?;
    if prefix.eq_ignore_ascii_case("U:1:") {
        Some(&body[4..])
    } else {
        None
    }
}

fn parse_nonzero_u32(raw: &str) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = raw.parse::<u32>().ok()?;
    (id > 0).then_some(id)
}

/// Parse accounts from a Steam `loginusers.vdf` file, ordered from most likely
/// active account to least recent.
#[must_use]
pub fn parse_loginusers_vdf(text: &str) -> Vec<SteamAccount> {
    let Ok(parsed) = Parser::parse(text, ParseOptions::default()) else {
        return Vec::new();
    };
    let Some(users) = find_object_ci(&parsed.data, "users") else {
        return Vec::new();
    };

    let mut by_id = BTreeMap::<u32, SteamAccount>::new();
    for (raw_id, val) in users {
        let Some(account_id) = parse_account_id(raw_id) else {
            continue;
        };
        let KeyValuesValue::Object(fields) = val else {
            continue;
        };
        let account = SteamAccount {
            account_id,
            persona_name: find_string_ci(fields, "PersonaName").unwrap_or_default(),
            account_name: find_string_ci(fields, "AccountName").unwrap_or_default(),
            most_recent: find_bool_ci(fields, "MostRecent"),
            auto_login: find_bool_ci(fields, "AutoLogin"),
            timestamp: find_u64_ci(fields, "Timestamp").unwrap_or(0),
        };
        by_id
            .entry(account_id)
            .and_modify(|existing| {
                if sort_key(&account) > sort_key(existing) {
                    *existing = account.clone();
                }
            })
            .or_insert(account);
    }

    let mut accounts: Vec<SteamAccount> = by_id.into_values().collect();
    accounts.sort_by_key(|a| std::cmp::Reverse(sort_key(a)));
    accounts
}

fn sort_key(account: &SteamAccount) -> (bool, bool, u64, u32) {
    (
        account.most_recent,
        account.auto_login,
        account.timestamp,
        account.account_id,
    )
}

fn find_object_ci<'a>(obj: &'a KeyValuesObject, key: &str) -> Option<&'a KeyValuesObject> {
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| match v {
            KeyValuesValue::Object(child) => Some(child),
            _ => None,
        })
}

fn find_string_ci(obj: &KeyValuesObject, key: &str) -> Option<String> {
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| value_as_string(v))
}

fn value_as_string(value: &KeyValuesValue) -> Option<String> {
    match value {
        KeyValuesValue::String(s) => Some(s.clone()),
        KeyValuesValue::Number(n) if n.is_finite() => Some(format!("{n}")),
        KeyValuesValue::Array(items) => items.last().and_then(value_as_string),
        KeyValuesValue::Object(_) | KeyValuesValue::Number(_) => None,
    }
}

fn find_bool_ci(obj: &KeyValuesObject, key: &str) -> bool {
    find_string_ci(obj, key).is_some_and(|v| v.trim() == "1")
}

fn find_u64_ci(obj: &KeyValuesObject, key: &str) -> Option<u64> {
    find_string_ci(obj, key).and_then(|v| v.trim().parse::<u64>().ok())
}

/// Read and parse `config/loginusers.vdf` under `steam_dir` (capped at 1 MiB).
pub(crate) fn read_loginusers_in(steam_dir: &Path) -> Vec<SteamAccount> {
    use std::io::Read as _;

    let vdf_path = steam_dir.join("config").join("loginusers.vdf");
    let Ok(file) = fs::File::open(&vdf_path) else {
        return Vec::new();
    };
    let mut buf = Vec::new();
    if file
        .take(MAX_LOGINUSERS_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() as u64 > MAX_LOGINUSERS_BYTES
    {
        return Vec::new();
    }
    String::from_utf8(buf).map_or_default(|text| parse_loginusers_vdf(&text))
}

/// Discover Steam accounts inside a single Steam installation directory.
/// Reads `config/loginusers.vdf` (size-capped) first, falling back to numeric
/// `userdata/` subdirectories if `loginusers.vdf` yields no accounts.
#[must_use]
pub fn discover_in_steam_dir(steam_dir: &Path) -> Vec<SteamAccount> {
    let accounts = read_loginusers_in(steam_dir);
    if !accounts.is_empty() {
        return accounts;
    }

    discover_userdata(steam_dir)
}

fn discover_userdata(steam_dir: &Path) -> Vec<SteamAccount> {
    let userdata_dir = steam_dir.join("userdata");
    let Ok(entries) = fs::read_dir(&userdata_dir) else {
        return Vec::new();
    };

    let mut found = Vec::<(bool, u32)>::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(account_id) = parse_nonzero_u32(&name) else {
            continue;
        };
        let has_deadlock = entry.path().join(DEADLOCK_APP_DIR).is_dir();
        found.push((has_deadlock, account_id));
    }

    found.sort_by_key(|&(has_deadlock, id)| std::cmp::Reverse((has_deadlock, id)));
    found
        .into_iter()
        .map(|(_, account_id)| SteamAccount {
            account_id,
            persona_name: String::new(),
            account_name: String::new(),
            most_recent: false,
            auto_login: false,
            timestamp: 0,
        })
        .collect()
}

/// Candidate Steam installation directories (discovered install plus OS defaults).
#[must_use]
pub(crate) fn discover_steam_dirs() -> Vec<PathBuf> {
    let mut candidates = Vec::<PathBuf>::new();
    if let Ok(steam) = SteamDir::locate() {
        candidates.push(steam.path().to_path_buf());
    }
    for dir in platform::default_steam_dirs() {
        if !candidates.contains(&dir) {
            candidates.push(dir);
        }
    }
    candidates
}

/// Discover Steam accounts across the user's Steam installation(s).
#[must_use]
pub fn discover_accounts() -> Vec<SteamAccount> {
    for dir in discover_steam_dirs() {
        let accounts = discover_in_steam_dir(&dir);
        if !accounts.is_empty() {
            return accounts;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::is_web_link;

    #[test]
    fn parse_account_id_handles_formats_and_rejects_invalid() {
        assert_eq!(parse_account_id("64826869"), Some(64_826_869));
        assert_eq!(parse_account_id("  76561198025092597  "), Some(64_826_869));
        assert_eq!(parse_account_id("[U:1:64826869]"), Some(64_826_869));
        assert_eq!(parse_account_id("u:1:64826869"), Some(64_826_869));
        assert_eq!(parse_account_id("4294967295"), Some(u32::MAX));
        assert_eq!(
            parse_account_id(&(STEAM_ID64_BASE + u64::from(u32::MAX)).to_string()),
            Some(u32::MAX)
        );

        for bad in [
            "",
            "   ",
            "0",
            &STEAM_ID64_BASE.to_string(),
            &((STEAM_ID64_BASE - 1).to_string()),
            &(STEAM_ID64_BASE + u64::from(u32::MAX) + 1).to_string(),
            "[U:1:0]",
            "[U:0:64826869]",
            "-64826869",
            "not-an-id",
            "64826869abc",
        ] {
            assert_eq!(parse_account_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parse_loginusers_vdf_orders_by_activity_and_deduplicates() {
        let id1 = STEAM_ID64_BASE + 1;
        let id2 = STEAM_ID64_BASE + 2;
        let vdf = format!(
            r#"
"users"
{{
	"{id1}"
	{{
		"AccountName"		"older_user"
		"PersonaName"		"Older"
		"MostRecent"		"0"
		"AutoLogin"		"0"
		"timestamp"		"1700000000"
	}}
	"76561198025092597"
	{{
		"AccountName"		"pureluxus"
		"PersonaName"		"luxus"
		"RememberPassword"		"1"
		"AutoLogin"		"1"
		"timestamp"		"1795801798"
	}}
	"{id2}"
	{{
		"AccountName"		"recent_user"
		"PersonaName"		"Recent"
		"MostRecent"		"1"
		"timestamp"		"1600000000"
	}}
	"invalid_key"
	{{
		"PersonaName"		"Ignored"
	}}
}}
"#
        );
        let accounts = parse_loginusers_vdf(&vdf);
        assert_eq!(accounts.len(), 3);
        assert_eq!(accounts[0].account_id, 2);
        assert!(accounts[0].most_recent);
        assert_eq!(accounts[1].account_id, 64_826_869);
        assert_eq!(accounts[1].display_label(), "luxus (64826869)");
        assert_eq!(accounts[2].account_id, 1);

        assert!(parse_loginusers_vdf("not valid vdf {{{{").is_empty());
    }

    #[test]
    fn discover_in_steam_dir_prefers_loginusers_respects_size_cap_and_falls_back_to_userdata() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join("config");
        let userdata = dir.path().join("userdata");
        fs::create_dir_all(&config_dir).unwrap();
        fs::create_dir_all(userdata.join("0")).unwrap();
        fs::create_dir_all(userdata.join("111111")).unwrap();
        fs::create_dir_all(userdata.join("64826869").join(DEADLOCK_APP_DIR)).unwrap();

        let fallback = discover_in_steam_dir(dir.path());
        assert_eq!(
            fallback.iter().map(|a| a.account_id).collect::<Vec<_>>(),
            vec![64_826_869, 111_111]
        );

        let vdf_path = config_dir.join("loginusers.vdf");
        fs::write(
            &vdf_path,
            "\"users\"\n{\n\t\"76561198025092597\"\n\t{\n\t\t\"PersonaName\" \"luxus\"\n\t\t\"AutoLogin\" \"1\"\n\t}\n}\n",
        )
        .unwrap();
        let from_vdf = discover_in_steam_dir(dir.path());
        assert_eq!(from_vdf.len(), 1);
        assert_eq!(from_vdf[0].account_id, 64_826_869);
        assert_eq!(from_vdf[0].persona_name, "luxus");

        // Oversized loginusers.vdf is refused and falls back to userdata without reading into memory.
        fs::write(&vdf_path, vec![b' '; (MAX_LOGINUSERS_BYTES + 1) as usize]).unwrap();
        let capped = discover_in_steam_dir(dir.path());
        assert_eq!(
            capped.iter().map(|a| a.account_id).collect::<Vec<_>>(),
            vec![64_826_869, 111_111]
        );
    }

    #[test]
    fn tracker_urls_match_expected_and_pass_web_link_guard() {
        assert_eq!(TrackerSite::DeadlockLabs.profile_url(0), None);
        let expected = [
            (
                TrackerSite::DeadlockLabs,
                "https://deadlocklabs.gg/player/64826869/",
            ),
            (
                TrackerSite::Deadchaps,
                "https://www.deadchaps.gg/player/64826869",
            ),
            (
                TrackerSite::Statlocker,
                "https://statlocker.gg/profile/64826869",
            ),
            (
                TrackerSite::DeadlockApi,
                "https://deadlock-api.com/tracker/players/64826869",
            ),
        ];
        for (site, url) in expected {
            let built = site.profile_url(64_826_869).unwrap();
            assert_eq!(built, url);
            assert!(is_web_link(&built));
        }
    }
}
