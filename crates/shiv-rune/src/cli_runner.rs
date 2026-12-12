//! Headless CLI subcommands and pre-window single-instance URI handoff.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use shiv_api::{Client, DownloadFile, GameBananaClient, ModDto};
use shiv_app::catalog_cache;
use shiv_app::cli::{Cli, CliCommand, parse};
use shiv_app::game_locator::{locate_game, set_game_root_override};
use shiv_app::ipc::{AcquireError, SingleInstanceGuard, try_focus_existing, try_forward_uri};
use shiv_core::complock;
use shiv_core::drift::{Drift, Published, drift};
use shiv_core::game::{self, GamePaths};
use shiv_core::health;
use shiv_core::install::{InstallGuard, ModMeta, install_with};
use shiv_core::launch::launch as launch_game;
use shiv_core::modprofile::{self, EncodeMode};
use shiv_core::mount::sync_shard_mounts;
use shiv_core::profiles::{self, Profiles};
use shiv_core::settings::{self, AppSettings};
use shiv_core::sidecar;
use shiv_core::vanilla;
use shiv_core::vpk_inspect;
use shiv_repair::{RepairStatus, apply_with, game_build, scan};

#[cfg(windows)]
fn attach_parent_console() {
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    // SAFETY: Win32 AttachConsole attaches the parent terminal for headless CLI
    // commands on Windows GUI subsystem builds; failure when detached is benign.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

/// Startup outcome from CLI / single-instance check before GUI initialization.
pub(crate) struct StartupLaunch {
    pub(crate) uri: Option<String>,
    pub(crate) _instance_guard: Option<SingleInstanceGuard>,
}

struct CollectedArgs {
    after_update: bool,
    is_probe_or_scene: bool,
    utf8_args: Vec<String>,
}

#[cfg(debug_assertions)]
fn match_rune_tooling_flag(arg: &str) -> Option<rune::tooling::FlagValue> {
    let (name, has_inline_value) = match arg.split_once('=') {
        Some((n, _)) => (n, true),
        None => (arg, false),
    };
    if name == "--help" || name == "-h" {
        return None;
    }
    let spec = rune::tooling::flags()
        .iter()
        .find(|f| f.name == name || f.short == Some(name))?;
    if has_inline_value {
        if matches!(spec.value, rune::tooling::FlagValue::None) {
            return None;
        }
        Some(rune::tooling::FlagValue::None)
    } else {
        Some(spec.value)
    }
}

fn collect_cli_args() -> CollectedArgs {
    let mut after_update = false;
    let mut is_scene_arg = false;
    let mut after_double_dash = false;
    let mut utf8_args = Vec::new();
    let mut raw_iter = std::env::args_os().skip(1).peekable();
    while let Some(raw) = raw_iter.next() {
        let Ok(s) = raw.into_string() else {
            attach_parent_console();
            eprintln!("error: non-UTF-8 command-line argument");
            process::exit(2);
        };
        if after_double_dash {
            utf8_args.push(s);
            continue;
        }
        if s == "--" {
            after_double_dash = true;
            utf8_args.push(s);
            continue;
        }
        if s == "--after-update" {
            after_update = true;
            continue;
        }
        if s == "--scene" {
            is_scene_arg = true;
            let _ = raw_iter.next();
            continue;
        }
        if s.starts_with("--scene=") {
            is_scene_arg = true;
            continue;
        }
        #[cfg(debug_assertions)]
        if let Some(val_kind) = match_rune_tooling_flag(&s) {
            is_scene_arg = true;
            match val_kind {
                rune::tooling::FlagValue::Required(_) => {
                    let _ = raw_iter.next();
                }
                rune::tooling::FlagValue::Optional(_) => {
                    let takes_next = raw_iter
                        .peek()
                        .and_then(|next| next.to_str())
                        .is_some_and(|next| !next.starts_with('-'));
                    if takes_next {
                        let _ = raw_iter.next();
                    }
                }
                _ => {}
            }
            continue;
        }
        utf8_args.push(s);
    }
    let is_probe_or_scene = is_scene_arg
        || std::env::var_os("SHIV_FRAME_PROBE").is_some_and(|v| !v.is_empty())
        || std::env::var_os("SHIV_SCROLL_SECS").is_some_and(|v| !v.is_empty());
    CollectedArgs {
        after_update,
        is_probe_or_scene,
        utf8_args,
    }
}

/// Run any CLI flag or subcommand before initializing the GUI window.
///
/// Exits the process directly for `--help`, `--version`, invalid flags,
/// headless subcommands, or when an existing interactive instance is running.
pub(crate) fn dispatch_before_gui(api_url: &str) -> StartupLaunch {
    let CollectedArgs {
        after_update,
        is_probe_or_scene,
        utf8_args,
    } = collect_cli_args();

    match parse(utf8_args, env!("CARGO_PKG_VERSION")) {
        Cli::Print(out) => {
            attach_parent_console();
            println!("{out}");
            process::exit(0);
        }
        Cli::Fail(err) => {
            attach_parent_console();
            eprintln!("{err}");
            process::exit(2);
        }
        Cli::Run { uri } => {
            if is_probe_or_scene {
                return StartupLaunch {
                    uri,
                    _instance_guard: None,
                };
            }
            if after_update {
                // Wait for the previous process to drop `instance.lock` before deciding another
                // instance is genuinely active.
                for _ in 0..100 {
                    match SingleInstanceGuard::acquire() {
                        Ok(guard) => {
                            return StartupLaunch {
                                uri,
                                _instance_guard: Some(guard),
                            };
                        }
                        Err(AcquireError::AlreadyRunning) => {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Err(AcquireError::Io(_)) => {
                            return StartupLaunch {
                                uri,
                                _instance_guard: None,
                            };
                        }
                    }
                }
                let _ = notify_running_instance(uri.as_deref());
                process::exit(0);
            }
            if notify_running_instance(uri.as_deref()) {
                process::exit(0);
            }
            match SingleInstanceGuard::acquire() {
                Ok(guard) => StartupLaunch {
                    uri,
                    _instance_guard: Some(guard),
                },
                Err(AcquireError::AlreadyRunning) => {
                    // Brief backoff handles the race while an earlier instance binds its IPC socket.
                    for _ in 0..6 {
                        std::thread::sleep(Duration::from_millis(50));
                        if notify_running_instance(uri.as_deref()) {
                            break;
                        }
                    }
                    process::exit(0);
                }
                Err(AcquireError::Io(_)) => StartupLaunch {
                    uri,
                    _instance_guard: None,
                },
            }
        }
        Cli::Command(cmd) => {
            attach_parent_console();
            if let Err(err) = run_command(cmd, api_url) {
                eprintln!("error: {err}");
                process::exit(1);
            }
            process::exit(0);
        }
    }
}

fn notify_running_instance(uri: Option<&str>) -> bool {
    match uri {
        Some(target) => try_forward_uri(target),
        None => try_focus_existing(),
    }
}

fn resolve_paths() -> Result<(AppSettings, GamePaths), String> {
    let app_settings = settings::load();
    set_game_root_override(
        app_settings
            .game_path_override
            .as_deref()
            .map(PathBuf::from),
    );
    let paths = locate_game().map_err(|e| e.to_string())?;
    Ok((app_settings, paths))
}

fn find_profile_id(list: &Profiles, target: &str) -> Result<String, String> {
    let needle = target.trim();
    list.profiles
        .iter()
        .find(|p| p.id == needle || p.name.eq_ignore_ascii_case(needle))
        .map(|p| p.id.clone())
        .ok_or_else(|| format!("profile not found: {needle}"))
}

fn run_command(cmd: CliCommand, api_url: &str) -> Result<(), String> {
    match cmd {
        CliCommand::Launch {
            profile,
            vanilla,
            no_fix,
        } => run_launch(profile.as_deref(), vanilla, no_fix),
        CliCommand::Status => run_status(),
        CliCommand::Repair { apply } => run_repair(apply),
        CliCommand::Update => run_update(api_url),
        CliCommand::ProfilesList => run_profiles_list(),
        CliCommand::ProfilesSwitch { target } => run_profiles_switch(&target),
        CliCommand::ProfileExportCode {
            target,
            include_gameinfo,
            include_crosshair,
        } => run_profile_export_code(&target, include_gameinfo, include_crosshair, api_url),
        CliCommand::ProfileExportFile {
            target,
            path,
            include_gameinfo,
            include_crosshair,
        } => run_profile_export_file(&target, &path, include_gameinfo, include_crosshair, api_url),
        CliCommand::ProfileImport { source, name } => {
            run_profile_import(&source, name.as_deref(), api_url)
        }
        CliCommand::Rpc => {
            let code = shiv_app::rpc::run_headless();
            if code == 0 {
                Ok(())
            } else {
                process::exit(code);
            }
        }
        CliCommand::LaunchWithCommand(cmd) => {
            let code = shiv_app::rpc::run_launch_with_command(&cmd);
            if code == 0 {
                Ok(())
            } else {
                process::exit(code);
            }
        }
    }
}

fn wait_and_restore_vanilla(paths: &GamePaths) {
    let start_deadline = Instant::now() + Duration::from_secs(60);
    while !game::running_at(&paths.root) && Instant::now() < start_deadline {
        std::thread::sleep(Duration::from_secs(1));
    }
    if !game::running_at(&paths.root) {
        let _ = vanilla::restore(paths);
        return;
    }
    while game::running_at(&paths.root) {
        std::thread::sleep(Duration::from_secs(2));
    }
    let _ = vanilla::restore(paths);
}

fn run_launch(profile: Option<&str>, vanilla: bool, no_fix: bool) -> Result<(), String> {
    let (app_settings, paths) = resolve_paths()?;
    if game::running_at(&paths.root) {
        println!("Deadlock is already running.");
        return Ok(());
    }
    if let Some(target) = profile {
        let loaded = profiles::load(&paths).map_err(|e| e.to_string())?;
        let target_id = find_profile_id(&loaded, target)?;
        if loaded.active != target_id {
            profiles::switch(&paths, &target_id).map_err(|e| e.to_string())?;
            println!("Switched profile to {target_id}");
        }
    }
    let sync_opts = || {
        let detected = shiv_core::steam_user::discover_accounts()
            .first()
            .map(|a| a.account_id);
        let preferred_account = app_settings.resolved_account_id(detected);
        if let Err(err) = shiv_core::launch_options::sync_before_launch(
            &app_settings.steam_launch_options,
            app_settings.steam_launch_options_managed,
            preferred_account,
        ) {
            eprintln!("warning: could not sync Steam LaunchOptions: {err}");
        }
    };
    if vanilla {
        vanilla::enable(&paths).map_err(|e| e.to_string())?;
        sync_opts();
        if let Err(err) = launch_game(&paths) {
            let _ = vanilla::restore(&paths);
            return Err(err.to_string());
        }
        println!("Launched Deadlock in vanilla mode; waiting for exit to restore mod mounts...");
        wait_and_restore_vanilla(&paths);
        println!("Restored mod mounts.");
        return Ok(());
    }
    if vanilla::is_active(&paths) {
        vanilla::restore(&paths).map_err(|e| e.to_string())?;
    }
    sync_shard_mounts(&paths).map_err(|e| e.to_string())?;
    if !no_fix && app_settings.auto_fix_mods {
        crate::repair::worker::ensure_vdata_history_ready();
        let build = game_build(&paths).unwrap_or(0);
        let report = scan(&paths, build).map_err(|e| e.to_string())?;
        let fixable: Vec<_> = report
            .mods
            .iter()
            .filter(|m| {
                matches!(
                    m.status,
                    RepairStatus::Fixable | RepairStatus::PartlyFixable
                )
            })
            .map(|m| m.mod_id.clone())
            .collect();
        if !fixable.is_empty() {
            let fixed = apply_with(&paths, &fixable, || game::running_at(&paths.root))
                .map_err(|e| e.to_string())?;
            println!("Auto-repaired {} mod(s).", fixed.fixed.len());
        }
    }
    sync_opts();
    launch_game(&paths).map_err(|e| e.to_string())?;
    println!("Launched Deadlock.");
    Ok(())
}

fn run_status() -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    let running = game::running_at(&paths.root);
    let mods = sidecar::group_all_shards(&paths.addons);
    let enabled = mods
        .iter()
        .filter(|m| m.vpks.iter().any(|v| v.enabled))
        .count();
    let conflicts = vpk_inspect::scan_conflicts(&paths.addons);
    let findings = health::check(&paths);

    println!("Game root: {}", paths.root.display());
    println!("Running:   {}", if running { "yes" } else { "no" });
    if let Ok(p) = profiles::load(&paths) {
        let name = p
            .profiles
            .iter()
            .find(|item| item.id == p.active)
            .map_or(p.active.as_str(), |item| item.name.as_str());
        println!("Profile:   {name} ({})", p.active);
    }
    println!(
        "Mods:      {} total, {enabled} enabled, {} file conflict pair(s)",
        mods.len(),
        conflicts.pairs.len()
    );
    println!("Health:    {} finding(s)", findings.len());
    for f in findings {
        println!("  - {}", f.detail);
    }
    Ok(())
}

fn run_repair(apply: bool) -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    crate::repair::worker::ensure_vdata_history_ready();
    let build = game_build(&paths).unwrap_or(0);
    let report = scan(&paths, build).map_err(|e| e.to_string())?;
    let fixable: Vec<_> = report
        .mods
        .iter()
        .filter(|m| {
            matches!(
                m.status,
                RepairStatus::Fixable | RepairStatus::PartlyFixable
            )
        })
        .map(|m| m.mod_id.clone())
        .collect();
    println!(
        "Scanned {} mod(s) for build {build}: {} fixable.",
        report.mods.len(),
        fixable.len()
    );
    for item in &report.mods {
        if item.status != RepairStatus::Works {
            println!(
                "  [{}] {}: {}",
                status_tag(item.status),
                item.name,
                item.summary
            );
        }
    }
    if apply && !fixable.is_empty() {
        let outcome = apply_with(&paths, &fixable, || game::running_at(&paths.root))
            .map_err(|e| e.to_string())?;
        println!("Applied repairs to {} mod(s).", outcome.fixed.len());
    }
    Ok(())
}

const fn status_tag(status: RepairStatus) -> &'static str {
    match status {
        RepairStatus::Works => "OK",
        RepairStatus::Fixable => "FIXABLE",
        RepairStatus::PartlyFixable => "PARTIAL",
        RepairStatus::NeedsUpdate => "NEEDS-UPDATE",
        RepairStatus::Fixed => "FIXED",
        RepairStatus::OriginalFiles => "ORIGINAL",
        RepairStatus::NotChecked => "UNCHECKED",
    }
}

fn run_profiles_list() -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    let loaded = profiles::load(&paths).map_err(|e| e.to_string())?;
    for p in &loaded.profiles {
        let marker = if p.id == loaded.active { "*" } else { " " };
        println!("{marker} {} ({})", p.name, p.id);
    }
    Ok(())
}

fn run_profiles_switch(target: &str) -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    if game::running_at(&paths.root) {
        return Err("cannot switch profiles while Deadlock is running".to_owned());
    }
    let loaded = profiles::load(&paths).map_err(|e| e.to_string())?;
    let target_id = find_profile_id(&loaded, target)?;
    profiles::switch(&paths, &target_id).map_err(|e| e.to_string())?;
    println!("Switched active profile to {target_id}");
    Ok(())
}

fn load_catalog_for_cli(api_url: &str) -> Vec<ModDto> {
    if let Some(cached) = catalog_cache::load()
        && !cached.mods.is_empty()
    {
        return cached.mods;
    }
    let client = Client::new(api_url);
    fetch_catalog(&client, api_url == crate::DEFAULT_API_URL).unwrap_or_default()
}

fn run_profile_export_code(
    target: &str,
    include_gameinfo: bool,
    include_crosshair: bool,
    api_url: &str,
) -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    let loaded = profiles::load(&paths).map_err(|e| e.to_string())?;
    let id = find_profile_id(&loaded, target)?;
    let catalog = load_catalog_for_cli(api_url);
    let (doc, warnings) = crate::profiles::share_worker::export_portable_profile_doc(
        &paths,
        &id,
        &catalog,
        None,
        include_gameinfo,
        include_crosshair,
    )?;
    for w in warnings {
        eprintln!("warning: {w}");
    }
    let code = modprofile::encode_share_code(&doc, EncodeMode::PortableShare)
        .map_err(|e| e.to_string())?;
    println!("{code}");
    Ok(())
}

fn run_profile_export_file(
    target: &str,
    out_path: &Path,
    include_gameinfo: bool,
    include_crosshair: bool,
    api_url: &str,
) -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    let loaded = profiles::load(&paths).map_err(|e| e.to_string())?;
    let id = find_profile_id(&loaded, target)?;
    let catalog = load_catalog_for_cli(api_url);
    let (doc, warnings) = crate::profiles::share_worker::export_portable_profile_doc(
        &paths,
        &id,
        &catalog,
        None,
        include_gameinfo,
        include_crosshair,
    )?;
    for w in warnings {
        eprintln!("warning: {w}");
    }
    modprofile::write_file(out_path, &doc).map_err(|e| e.to_string())?;
    println!(
        "Exported {} mod(s) to {}",
        doc.mods.len(),
        out_path.display()
    );
    Ok(())
}

fn looks_like_profile_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    Path::new(trimmed).extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("modprofile") || ext.eq_ignore_ascii_case("json")
    }) || trimmed.contains('/')
        || trimmed.contains('\\')
}

fn run_profile_import(source: &str, name: Option<&str>, api_url: &str) -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    if game::running_at(&paths.root) {
        return Err("cannot import profiles while Deadlock is running".to_owned());
    }
    let catalog = load_catalog_for_cli(api_url);
    let source_path = Path::new(source);
    let resolved = if source_path.exists() {
        crate::profiles::share_worker::resolve_modprofile_file(&paths, source_path, &catalog)?
    } else if looks_like_profile_path(source)
        && !source
            .trim()
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("mp1:"))
        && !source.trim().starts_with('{')
        && !source.trim().starts_with("http://")
        && !source.trim().starts_with("https://")
    {
        return Err(format!("profile file not found: {}", source_path.display()));
    } else {
        crate::profiles::share_worker::resolve_share_input(&paths, api_url, source, &catalog)?
    };
    let target_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or(resolved.name)
        .unwrap_or_else(|| "Imported Profile".to_owned());
    let cancel = AtomicBool::new(false);
    let apply = crate::profiles::ImportApplyOptions {
        gameinfo: resolved.preview.gameinfo.is_some(),
        crosshair: false,
        autoexec: false,
    };
    let outcome = crate::profiles::share_worker::execute_share_import(
        &paths,
        api_url,
        &resolved.preview,
        &target_name,
        resolved.description.as_deref().unwrap_or(""),
        apply,
        &cancel,
        |done, total, item_name| {
            println!("[{done}/{total}] {item_name}");
        },
    )?;
    for w in &outcome.warnings {
        eprintln!("warning: {w}");
    }
    println!(
        "Imported profile \"{}\" ({} downloaded, {} reused from Vault, {} skipped).",
        outcome.profile_name, outcome.downloaded, outcome.vault_reused, outcome.skipped
    );
    Ok(())
}

fn fetch_catalog(client: &Client, allow_gb_fallback: bool) -> Result<Vec<ModDto>, String> {
    match client.list_mods() {
        Ok(mods) if !mods.is_empty() || !allow_gb_fallback => Ok(mods),
        Ok(_) => GameBananaClient::default()
            .list_deadlock_mods(5)
            .map_err(|e| e.to_string()),
        Err(err) => {
            if allow_gb_fallback {
                GameBananaClient::default()
                    .list_deadlock_mods(5)
                    .map_err(|_| err.to_string())
            } else {
                Err(err.to_string())
            }
        }
    }
}

fn fetch_downloads(
    client: &Client,
    dto: &ModDto,
    allow_gb_fallback: bool,
) -> Result<Vec<DownloadFile>, String> {
    match client.downloads(&dto.remote_id) {
        Ok(files) if !files.is_empty() || !allow_gb_fallback => Ok(files),
        Ok(_) => GameBananaClient::default()
            .download_files(&dto.remote_id, dto.is_audio)
            .map_err(|e| e.to_string()),
        Err(err) => {
            if allow_gb_fallback {
                GameBananaClient::default()
                    .download_files(&dto.remote_id, dto.is_audio)
                    .map_err(|_| err.to_string())
            } else {
                Err(err.to_string())
            }
        }
    }
}

fn pick_update_file<'a>(
    files: &'a [DownloadFile],
    recorded: Option<&[String]>,
) -> Option<&'a DownloadFile> {
    if files.len() == 1 {
        return files.first();
    }
    if let Some(prev) = recorded
        && prev.len() == 1
    {
        return files.iter().find(|f| f.name.trim() == prev[0].trim());
    }
    None
}

fn safe_archive_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(['/', '\\', '\0'])
    {
        "mod.zip"
    } else {
        trimmed
    }
}

fn run_update(api_url: &str) -> Result<(), String> {
    let (_, paths) = resolve_paths()?;
    let installed = sidecar::group_all_shards(&paths.addons);
    let client = Client::new(api_url);
    let allow_gb_fallback = api_url == crate::DEFAULT_API_URL;
    let raw_catalog = fetch_catalog(&client, allow_gb_fallback)?;
    let by_id: BTreeMap<&str, &ModDto> = raw_catalog.iter().map(|m| (m.id.as_str(), m)).collect();
    let by_remote: BTreeMap<&str, &ModDto> = raw_catalog
        .iter()
        .map(|m| (m.remote_id.as_str(), m))
        .collect();

    let mut updated = 0usize;
    let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
    for item in &installed {
        let Some(sc) = item.sidecar.as_ref() else {
            continue;
        };
        if sidecar::is_local(&sc.mod_id) || sc.mod_id.starts_with(complock::MOD_PREFIX) {
            continue;
        }
        let dto = by_id.get(sc.mod_id.as_str()).copied().or_else(|| {
            sc.mod_id
                .strip_prefix("gb-")
                .and_then(|rid| by_remote.get(rid).copied())
        });
        let Some(dto) = dto else {
            continue;
        };
        let Some(ver) = dto.version() else {
            continue;
        };
        let revs: BTreeSet<String> = std::iter::once(ver.to_owned()).collect();
        if drift(item, &Published::Current(revs)) != Drift::UpdateAvailable {
            continue;
        }
        let files = fetch_downloads(&client, dto, allow_gb_fallback)?;
        let Some(dl) = pick_update_file(&files, sc.files.as_deref()) else {
            println!(
                "Skipping {}: multiple download variants available (update in GUI).",
                dto.name
            );
            continue;
        };
        if !dl.url.starts_with("https://") || dl.url.chars().any(char::is_control) {
            return Err(format!("refused unsafe download URL for {}", dto.name));
        }
        let dest = tempdir.path().join(safe_archive_name(&dl.name));
        client
            .fetch(&dl.url, &dest, |_, _| {})
            .map_err(|e| e.to_string())?;
        let meta = ModMeta {
            mod_id: dto.id.clone(),
            name: dto.name.clone(),
            version: dto.version().map(ToOwned::to_owned),
            version_label: dto.version().map(ToOwned::to_owned),
            thumbnail_url: dto.effective_thumbnail_url().map(ToOwned::to_owned),
            nsfw: dto.is_nsfw,
            hero: dto.hero.clone(),
            category: dto.category.clone(),
        };
        let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
        install_with(
            &dest,
            meta,
            &paths,
            || game::running_at(&paths.root),
            guard.permit(),
        )
        .map_err(|e| e.to_string())?;
        println!("Updated {} to {ver}", dto.name);
        updated += 1;
    }
    if updated == 0 {
        println!("All catalog mods are up to date.");
    }
    Ok(())
}
