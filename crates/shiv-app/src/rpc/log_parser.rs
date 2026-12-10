//! Zero-regex Deadlock `console.log` event parser and incremental log reader.

use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use super::game_state::{GamePhase, GameState, MatchMode};

const HIDEOUT_MAPS: &[&str] = &["dl_hideout"];
/// Maximum tail window scanned on initial resync (10 MiB, matching `deadlock-rpc`).
pub const RESYNC_BYTES: u64 = 10 * 1024 * 1024;
const MAX_READ_CHUNK_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum Event {
    MapCreated(String),
    MapInfo(String),
    StartMatchmaking,
    StopMatchmaking,
    LobbyCreated,
    LobbyDestroyed,
    Spectating,
    ServerConnected(String),
    HeroLoaded(String),
    HeroVmdl(String),
    ServerDisconnected(String),
    LoopModeMenu,
    GameStateChanged { name: String, id: u32 },
    HideoutLobbyState { lobby_id: i64 },
    HostActivate(String),
    ServerShutdown(String),
    AppShutdown,
    PrecachingHeroes(u32),
    PlayerInfo(u32),
    BotInit,
    BotMatchRequested,
}

/// Worker body: read newly appended lines starting at `offset`, returning `(lines, new_offset)`.
/// When `skip_partial` is true, drops the potentially cut first line at the seek boundary.
#[must_use]
pub fn read_lines_from(path: &Path, offset: u64, skip_partial: bool) -> (Vec<String>, u64) {
    let Ok(mut file) = fs::File::open(path) else {
        return (Vec::new(), offset);
    };
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return (Vec::new(), offset);
    }
    let mut bytes = Vec::new();
    if file
        .take(MAX_READ_CHUNK_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return (Vec::new(), offset);
    }
    let read_len = u64::try_from(bytes.len()).unwrap_or(0);
    let next_offset = offset.saturating_add(read_len);
    let content = String::from_utf8_lossy(&bytes);
    let mut lines = content.lines();
    if skip_partial {
        lines.next();
    }
    (lines.map(str::to_owned).collect(), next_offset)
}

/// Process a single `console.log` line and update `state` in place.
pub fn process_line(line: &str, state: &mut GameState) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }

    if state.local_account_id.is_none()
        && let Some(id) = parse_steam3_account_id(trimmed)
    {
        state.local_account_id = Some(id);
    }

    if let Some((party_id, event_name, account_id)) = parse_party_event(trimmed) {
        state.apply_party_event(party_id, event_name, account_id);
    }

    let is_hideout_map = state
        .map_name
        .as_deref()
        .is_some_and(|m| HIDEOUT_MAPS.contains(&m));

    if let Some(event) = parse_event(trimmed) {
        apply_event(event, state, is_hideout_map);
    }
}

/// Normalize a raw hero identifier from the log into a lowercase `hero_<name>` key,
/// stripping trailing `_v<digits>` version suffixes.
#[must_use]
pub fn normalize_hero_key(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let base = lower.rfind('_').map_or(lower.as_str(), |pos| {
        let suffix = &lower[pos + 1..];
        let is_version = suffix.starts_with('v')
            && suffix.len() > 1
            && suffix[1..].bytes().all(|b| b.is_ascii_digit());
        if is_version {
            &lower[..pos]
        } else {
            lower.as_str()
        }
    });
    if base.starts_with("hero_") {
        base.to_owned()
    } else {
        format!("hero_{base}")
    }
}

fn parse_event(line: &str) -> Option<Event> {
    if let Some(map) = parse_created_physics(line) {
        return Some(Event::MapCreated(map.to_owned()));
    }
    if let Some(map) = parse_map_info(line)
        && map != "start"
    {
        return Some(Event::MapInfo(map.to_owned()));
    }
    if line.contains("k_EMsgClientToGCStartMatchmaking") {
        return Some(Event::StartMatchmaking);
    }
    if line.contains("k_EMsgClientToGCStopMatchmaking") {
        return Some(Event::StopMatchmaking);
    }
    if let Some(created) = parse_lobby_lifecycle(line) {
        return Some(if created {
            Event::LobbyCreated
        } else {
            Event::LobbyDestroyed
        });
    }
    if line.contains("Playing Broadcast") {
        return Some(Event::Spectating);
    }
    if let Some(addr) = parse_server_connect(line) {
        return Some(Event::ServerConnected(addr.to_ascii_lowercase()));
    }
    if let Some(hero) = parse_loaded_hero(line) {
        return Some(Event::HeroLoaded(normalize_hero_key(hero)));
    }
    if let Some(hero) = parse_client_hero_vmdl(line) {
        return Some(Event::HeroVmdl(normalize_hero_key(hero)));
    }
    if let Some(reason) = parse_server_disconnect(line) {
        return Some(Event::ServerDisconnected(reason.to_ascii_uppercase()));
    }
    if parse_loop_mode_menu(line) {
        return Some(Event::LoopModeMenu);
    }
    if let Some((name, id)) = parse_change_game_state(line) {
        return Some(Event::GameStateChanged {
            name: name.to_ascii_lowercase(),
            id,
        });
    }
    if let Some(lobby_id) = parse_hideout_lobby_state(line) {
        return Some(Event::HideoutLobbyState { lobby_id });
    }
    if let Some(map) = parse_host_activate(line) {
        return Some(Event::HostActivate(map.to_ascii_lowercase()));
    }
    if let Some(reason) = parse_server_shutdown(line) {
        return Some(Event::ServerShutdown(reason.to_ascii_uppercase()));
    }
    if line.contains("Dispatching EventAppShutdown_t") || line.contains("Source2Shutdown") {
        return Some(Event::AppShutdown);
    }
    if let Some(count) = parse_precaching_heroes(line) {
        return Some(Event::PrecachingHeroes(count));
    }
    if let Some(count) = parse_player_info(line) {
        return Some(Event::PlayerInfo(count));
    }
    if parse_bot_init(line) {
        return Some(Event::BotInit);
    }
    if line.contains("CCitadel_PlayController::StartBotMatch") {
        return Some(Event::BotMatchRequested);
    }
    None
}

fn apply_event(event: Event, state: &mut GameState, is_hideout_map: bool) {
    match event {
        Event::MapCreated(map) | Event::MapInfo(map) => apply_map(state, &map),
        Event::StartMatchmaking => {
            if matches!(state.phase, GamePhase::Hideout | GamePhase::MainMenu) {
                state.enter_queue();
            }
        }
        Event::StopMatchmaking => {
            state.bot_match_pending = false;
            if state.phase == GamePhase::InQueue {
                state.leave_queue();
            }
        }
        Event::LobbyCreated => enter_match_intro_if_ready(state),
        Event::LobbyDestroyed => state.end_match(),
        Event::Spectating => {
            state.enter_spectating();
            state.hideout_loaded = false;
        }
        Event::ServerConnected(addr) => apply_server_connected(state, &addr),
        Event::HeroLoaded(hero) => {
            if state.phase != GamePhase::Hideout || state.hideout_loaded {
                state.apply_hero_signal(&hero);
            }
        }
        Event::HeroVmdl(hero) => state.apply_hero_signal(&hero),
        Event::ServerDisconnected(reason) => apply_server_disconnected(state, &reason),
        Event::LoopModeMenu => end_active_match(state),
        Event::GameStateChanged { name, id } => {
            apply_game_state_change(state, &name, id, is_hideout_map);
        }
        Event::HideoutLobbyState { lobby_id } => {
            if lobby_id == 0 && state.phase == GamePhase::Hideout {
                state.clear_party();
            }
        }
        Event::HostActivate(map) => {
            if HIDEOUT_MAPS.contains(&map.as_str()) {
                state.hideout_loaded = true;
            }
        }
        Event::ServerShutdown(reason) => {
            if reason.contains("EXITING") {
                state.reset();
            }
        }
        Event::AppShutdown => state.reset(),
        Event::PrecachingHeroes(count) => {
            if count > 0 {
                state.hideout_loaded = false;
            }
        }
        Event::PlayerInfo(count) => apply_player_info(state, count, is_hideout_map),
        Event::BotInit => {
            if matches!(state.phase, GamePhase::MatchIntro | GamePhase::InMatch)
                && state.match_mode == MatchMode::Unknown
            {
                state.match_mode = MatchMode::BotMatch;
            }
        }
        Event::BotMatchRequested => state.bot_match_pending = true,
    }
}

fn enter_match_intro_if_ready(state: &mut GameState) {
    state.prepare_match_hero_tracking();
    if matches!(
        state.phase,
        GamePhase::MainMenu | GamePhase::Hideout | GamePhase::InQueue | GamePhase::MatchIntro
    ) {
        state.enter_match_intro();
    }
}

fn end_active_match(state: &mut GameState) {
    if matches!(
        state.phase,
        GamePhase::InMatch | GamePhase::MatchIntro | GamePhase::Spectating
    ) {
        state.end_match();
    }
}

fn apply_server_connected(state: &mut GameState, addr: &str) {
    if addr.contains("loopback") {
        return;
    }
    state.local_server = addr.starts_with("127.0.0.1");
    enter_match_intro_if_ready(state);
}

fn apply_server_disconnected(state: &mut GameState, reason: &str) {
    if reason.contains("EXITING") {
        state.reset();
    } else if !reason.contains("LOOPDEACTIVATE") {
        end_active_match(state);
    }
}

fn apply_game_state_change(state: &mut GameState, name: &str, id: u32, is_hideout_map: bool) {
    if state.phase == GamePhase::Spectating || is_hideout_map || state.hideout_loaded {
        return;
    }
    if name == "matchintro" || id == 4 {
        state.enter_match_intro();
    } else if name == "gameinprogress" || name == "inprogress" || id == 7 {
        state.start_match();
    } else if name == "postgame" || id == 6 {
        state.end_match();
    }
}

fn apply_player_info(state: &mut GameState, count: u32, is_hideout_map: bool) {
    if state.phase == GamePhase::Hideout && is_hideout_map && count > 0 {
        state.apply_hideout_player_count(count);
    } else if matches!(state.phase, GamePhase::MatchIntro | GamePhase::InMatch) {
        if count > 0 {
            state.pending_player_count = state.pending_player_count.max(count);
        }
        if state.phase == GamePhase::InMatch {
            try_infer_mode(state);
        }
    }
}

fn try_infer_mode(state: &mut GameState) {
    if state.match_mode != MatchMode::Unknown || state.pending_player_count == 0 {
        return;
    }
    if state.map_name.as_deref() == Some("dl_midtown") {
        if state.pending_player_count >= 9 {
            state.match_mode = MatchMode::Standard;
        } else if state.pending_player_count >= 4 {
            state.match_mode = MatchMode::StreetBrawl;
        }
    }
}

fn apply_map(state: &mut GameState, map_name: &str) {
    if state.phase == GamePhase::Spectating {
        return;
    }
    let map_lower = map_name.to_ascii_lowercase();
    if map_lower.is_empty() || map_lower == "<empty>" {
        return;
    }
    if HIDEOUT_MAPS.contains(&map_lower.as_str()) {
        state.enter_hideout();
        state.map_name = Some(map_lower);
        return;
    }

    state.map_name = Some(map_lower.clone());
    state.match_mode = MatchMode::Unknown;

    match map_lower.as_str() {
        "new_player_basics" => state.match_mode = MatchMode::TrainingRange,
        "street_test" | "street_test_bridge" => state.match_mode = MatchMode::Standard,
        "dl_midtown" if state.local_server => state.match_mode = MatchMode::Explore,
        "dl_midtown" if state.bot_match_pending => state.match_mode = MatchMode::BotMatch,
        _ => {}
    }

    if matches!(
        state.phase,
        GamePhase::MatchIntro
            | GamePhase::InQueue
            | GamePhase::MainMenu
            | GamePhase::Hideout
            | GamePhase::InMatch
            | GamePhase::PostMatch
    ) {
        state.enter_match();
        try_infer_mode(state);
    }
}

fn parse_steam3_account_id(line: &str) -> Option<u32> {
    let (_, after) = line.split_once("[U:1:")?;
    let (digits, _) = after.split_once(']')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = digits.parse::<u32>().ok()?;
    (id > 0).then_some(id)
}

fn parse_party_event(line: &str) -> Option<(u64, &str, u64)> {
    let (_, rest) = line.split_once("CMsgGCToClientPartyEvent:")?;
    let (_, inside) = rest.split_once('{')?;
    let (body, _) = inside.split_once('}')?;
    let (_, after_party) = body.split_once("party_id:")?;
    let party_id = first_word(after_party)?.parse::<u64>().ok()?;
    let (_, after_event) = after_party.split_once("event:")?;
    let event_name = first_word(after_event)?;
    if !event_name.starts_with("k_e") {
        return None;
    }
    let (_, after_acct) = after_event.split_once("initiator_account_id:")?;
    let account_id = first_word(after_acct)?.parse::<u64>().ok()?;
    Some((party_id, event_name, account_id))
}

fn parse_created_physics(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[Client] Created physics for")?;
    let token = first_word(rest)?;
    (!token.is_empty()).then_some(token)
}

fn parse_map_info(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[Client] Map:")?;
    let rest = rest.trim_start().strip_prefix('"')?;
    let (map, _) = rest.split_once('"')?;
    (!map.is_empty()).then_some(map)
}

fn parse_lobby_lifecycle(line: &str) -> Option<bool> {
    let (_, rest) = line.split_once("Lobby ")?;
    let mut parts = rest.split_whitespace();
    let lobby_id = parts.next()?;
    if !all_digits(lobby_id) || parts.next()? != "for" || parts.next()? != "Match" {
        return None;
    }
    let match_id = parts.next()?;
    if !all_digits(match_id) {
        return None;
    }
    match parts.next()? {
        "created" => Some(true),
        "destroyed" => Some(false),
        _ => None,
    }
}

fn parse_server_connect(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[Client] CL:")?;
    let (_, after_to) = rest.split_once("Connected to '")?;
    let (addr, _) = after_to.split_once('\'')?;
    (!addr.is_empty()).then_some(addr)
}

fn parse_loaded_hero(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[Server] Loaded hero ")?;
    let (slot, after_slash) = rest.split_once('/')?;
    if !all_digits(slot) {
        return None;
    }
    let hero = take_ident(after_slash);
    hero.starts_with("hero_").then_some(hero)
}

fn parse_client_hero_vmdl(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("VMDL Camera Pose Success!")?;
    let (_, after_models) = rest.split_once("models/heroes")?;
    let after_prefix = after_models
        .strip_prefix('/')
        .or_else(|| after_models.strip_prefix("_wip/"))
        .or_else(|| after_models.strip_prefix("_staging/"))?;
    let (hero, _) = after_prefix.split_once('/')?;
    let ident = take_ident(hero);
    (!ident.is_empty() && ident.len() == hero.len()).then_some(ident)
}

fn parse_server_disconnect(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[Client] Disconnecting from server:")?;
    first_word(rest)
}

fn parse_loop_mode_menu(line: &str) -> bool {
    line.split_once("LoopMode:")
        .is_some_and(|(_, rest)| rest.trim_start().starts_with("menu"))
}

fn parse_change_game_state(line: &str) -> Option<(&str, u32)> {
    let (_, rest) = line.split_once("ChangeGameState:")?;
    let mut parts = rest.split_whitespace();
    let name = parts.next()?;
    let id_token = parts.next()?.strip_prefix('(')?.strip_suffix(')')?;
    let id = id_token.parse::<u32>().ok()?;
    Some((name, id))
}

fn parse_hideout_lobby_state(line: &str) -> Option<i64> {
    let (_, rest) = line.split_once("[Hideout] Hideout Lobby Connection State:")?;
    let mut parts = rest.split_whitespace();
    let _state = parts.next()?;
    let id_token = parts.next()?.strip_prefix('(')?.strip_suffix(')')?;
    id_token.parse::<i64>().ok()
}

fn parse_host_activate(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[HostStateManager] Host activate:")?;
    let open = rest.rfind('(')?;
    let inner = &rest[open + 1..];
    let (map, _) = inner.split_once(')')?;
    (!map.is_empty()).then_some(map)
}

fn parse_server_shutdown(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("[Server] SV:")?;
    let (_, after) = rest.split_once("Server shutting down:")?;
    first_word(after)
}

fn parse_precaching_heroes(line: &str) -> Option<u32> {
    let (_, rest) = line.split_once("Precaching ")?;
    let (digits, after) = rest.split_once(" heroes in CCitadelGameRules")?;
    let _ = after;
    digits.parse::<u32>().ok()
}

fn parse_player_info(line: &str) -> Option<u32> {
    let (_, rest) = line.split_once("[Client] Players:")?;
    let mut parts = rest.split_whitespace();
    let count = parts.next()?.parse::<u32>().ok()?;
    let bots_open = parts.next()?;
    if !bots_open.starts_with('(') || !all_digits(&bots_open[1..]) {
        return None;
    }
    if parts.next()? != "bots)" || parts.next()? != "/" {
        return None;
    }
    let humans = parts.next()?;
    if !all_digits(humans) || parts.next()? != "humans" {
        return None;
    }
    Some(count)
}

fn parse_bot_init(line: &str) -> bool {
    let Some((_, rest)) = line.split_once("Initializing bot for player slot ") else {
        return false;
    };
    let Some((slot, after)) = rest.split_once(':') else {
        return false;
    };
    all_digits(slot) && after.trim_start().starts_with("k_ECitadelBotDifficulty_")
}

fn first_word(s: &str) -> Option<&str> {
    s.split_whitespace().next()
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn take_ident(s: &str) -> &str {
    let end = s
        .bytes()
        .position(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
        .unwrap_or(s.len());
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDEOUT: &[&str] = &[
        "[Client] CL:  Connected to '127.0.0.1:27015'",
        "[Client] Map: \"dl_hideout\"",
        "[Client] Players: 1 (0 bots) / 31 humans",
        "[HostStateManager] Host activate: Loading (dl_hideout)",
        "[Client] Created physics for dl_hideout",
    ];

    const REMOTE_MATCH: &[&str] = &[
        "[GCClient] Send msg 9010 (k_EMsgClientToGCStartMatchmaking), 257 bytes",
        "Lobby 102202411321393878 for Match 151046972 created",
        "[Client] Disconnecting from server: NETWORK_DISCONNECT_LOOPDEACTIVATE",
        "[Client] CL:  Connected to '=[A:1:831046672:52895]'",
        "[Client] Map: \"start\"",
        "[Client] Players: 1 (0 bots) / 31 humans",
        "[HostStateManager] Host activate: Remote Connect (=[A:1:831046672:52895])",
        "OnGameStateChanged: MatchIntro (4)",
        "[Client] Created physics for dl_midtown",
    ];

    const LEAVE_MATCH: &[&str] = &[
        "[Client] Disconnecting from server: NETWORK_DISCONNECT_DISCONNECT_BY_USER",
        "[HostStateManager] Host activate: Idle (levelload)",
        "[Client] CL:  Connected to 'loopback:1'",
        "[Client] Map: \"<empty>\"",
    ];

    const BOT_MATCH_START: &str =
        "Job CCitadel_PlayController::StartBotMatch has spent >3.000ms without yielding: 10.908ms";

    fn replay(state: &mut GameState, lines: &[&str]) {
        for line in lines {
            process_line(&format!("12/08 18:09:23 {line}"), state);
        }
    }

    fn in_hideout() -> GameState {
        let mut gs = GameState::new();
        gs.enter_main_menu();
        replay(&mut gs, HIDEOUT);
        assert_eq!(gs.phase, GamePhase::Hideout);
        gs
    }

    #[test]
    fn explore_nyc_on_local_server() {
        let mut gs = in_hideout();
        replay(
            &mut gs,
            &[
                "Loading map \"dl_midtown\"",
                "[Client] Disconnecting from server: NETWORK_DISCONNECT_LOOPDEACTIVATE",
                "[Client] CL:  Connected to '127.0.0.1:27015'",
                "[Client] Map: \"dl_midtown\"",
                "[Client] Players: 1 (0 bots) / 31 humans",
                "[Server] Created physics for dl_midtown",
                "[HostStateManager] Host activate: Loading (dl_midtown)",
                "ChangeGameState: GameInProgress (7)",
                "[Client] Created physics for dl_midtown",
            ],
        );
        assert_eq!(gs.phase, GamePhase::InMatch);
        assert_eq!(gs.match_mode, MatchMode::Explore);
    }

    #[test]
    fn standard_and_street_brawl_inferred_from_player_count() {
        let mut gs = in_hideout();
        replay(&mut gs, REMOTE_MATCH);
        replay(&mut gs, &["[Client] Players: 12 (0 bots) / 12 humans"]);
        assert_eq!(gs.match_mode, MatchMode::Standard);

        let mut brawl = in_hideout();
        replay(&mut brawl, REMOTE_MATCH);
        replay(&mut brawl, &["[Client] Players: 6 (0 bots) / 6 humans"]);
        assert_eq!(brawl.match_mode, MatchMode::StreetBrawl);
    }

    #[test]
    fn remote_bot_match_and_flag_clearing() {
        let mut gs = in_hideout();
        replay(&mut gs, &[BOT_MATCH_START]);
        replay(&mut gs, REMOTE_MATCH);
        assert_eq!(gs.phase, GamePhase::InMatch);
        assert_eq!(gs.match_mode, MatchMode::BotMatch);
        assert!(gs.match_elapsed().is_some());

        replay(&mut gs, LEAVE_MATCH);
        replay(&mut gs, HIDEOUT);
        replay(&mut gs, REMOTE_MATCH);
        assert_eq!(gs.match_mode, MatchMode::Unknown);
    }

    #[test]
    fn training_range_hero_vmdl_party_and_account_id() {
        let mut gs = in_hideout();
        replay(
            &mut gs,
            &[
                "SteamID [U:1:64826869] connected",
                "CMsgGCToClientPartyEvent: { party_id: 99 event: k_eJoinedParty initiator_account_id: 11111 }",
                "VMDL Camera Pose Success! models/heroes_staging/shiv_v2/shiv.vmdl",
            ],
        );
        assert_eq!(gs.local_account_id, Some(64_826_869));
        assert_eq!(gs.party_size, 2);
        assert_eq!(gs.hero_key.as_deref(), Some("hero_shiv"));

        replay(
            &mut gs,
            &[
                "Loading map \"new_player_basics\"",
                "[Client] CL:  Connected to '127.0.0.1:27015'",
                "[Client] Map: \"new_player_basics\"",
                "Initializing bot for player slot 2: k_ECitadelBotDifficulty_Easy",
                "[Client] Created physics for new_player_basics",
                "[Server] Loaded hero 0/hero_hornet_v3",
            ],
        );
        assert_eq!(gs.phase, GamePhase::InMatch);
        assert_eq!(gs.match_mode, MatchMode::TrainingRange);
        assert_eq!(gs.hero_key.as_deref(), Some("hero_hornet"));
    }

    #[test]
    fn normalize_hero_key_strips_version_and_adds_prefix() {
        assert_eq!(normalize_hero_key("shiv_v2"), "hero_shiv");
        assert_eq!(normalize_hero_key("hero_hornet_v10"), "hero_hornet");
        assert_eq!(normalize_hero_key("HERO_Digger"), "hero_digger");
    }
}
