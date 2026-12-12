//! The calls that shipped without the install lock, against the current
//! signatures. `6c5beb5` added the lock at the edit dialog's `set_pak`.
//! `8b37a9b` added it at the interchange import's `install_files`. Both
//! calls, as they were, must fail naming `InstallPermit`, and every public
//! pak-mutating entrypoint is type-pinned to take [`InstallPermit`].

use std::path::{Path, PathBuf};
use std::process::Command;

use shiv_core::addons::InstalledVpk;
use shiv_core::complock;
use shiv_core::game::GamePaths;
use shiv_core::install::{
    self, InstallError, InstallMode, InstallPermit, Limits, ModMeta, Replaced, SlotChoice,
    SlotPlaced,
};
use shiv_core::profiles::{self, ProfileError};
use shiv_core::registry::{self, AddedSource, RegistryError};
use shiv_core::reset::{self, Backup, ResetError};
use shiv_core::sidecar::{self, InstalledMod, Move, Sidecar, SidecarError};

const FORGOTTEN: &str = r#"
fn interchange_import_before_8b37a9b(
    files: &[std::path::PathBuf],
    meta: shiv_core::install::ModMeta,
    paths: &shiv_core::game::GamePaths,
    game_running: &dyn Fn() -> bool,
) -> Result<shiv_core::sidecar::Sidecar, shiv_core::install::InstallError> {
    shiv_core::install::install_files(files, meta, paths, game_running)
}

fn set_pak_before_6c5beb5(
    addons: &std::path::Path,
    mods: &[shiv_core::sidecar::InstalledMod],
    index: usize,
    pak: u32,
) -> Result<(), shiv_core::sidecar::SidecarError> {
    shiv_core::sidecar::set_pak(addons, mods, index, pak)
}

fn next_pak_from_outside(addons: &std::path::Path) -> Result<u32, shiv_core::addons::AddonsError> {
    shiv_core::addons::next_pak(addons)
}

fn claim_reusable_without_permit(
    addons: &std::path::Path,
    part: &shiv_core::complock::Part,
) -> std::io::Result<Option<shiv_core::complock::ReusedPart>> {
    shiv_core::complock::claim_reusable(addons, part)
}
"#;

#[test]
#[allow(
    clippy::type_complexity,
    reason = "explicit fn-pointer signature pins for every InstallPermit entrypoint"
)]
fn public_pak_entrypoints_require_install_permit() {
    let _: fn(
        &Path,
        ModMeta,
        &GamePaths,
        fn() -> bool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_with;
    let _: fn(
        &Path,
        ModMeta,
        &GamePaths,
        fn() -> bool,
        &std::sync::atomic::AtomicBool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_with_cancel;
    let _: fn(
        &Path,
        ModMeta,
        &GamePaths,
        fn() -> bool,
        Limits,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_with_limits;
    let _: fn(
        &Path,
        ModMeta,
        &GamePaths,
        fn() -> bool,
        Limits,
        &std::sync::atomic::AtomicBool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_with_limits_cancel;
    let _: fn(
        &[PathBuf],
        ModMeta,
        InstallMode,
        &GamePaths,
        fn() -> bool,
        &std::sync::atomic::AtomicBool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_archives_with_cancel;
    let _: fn(
        &[PathBuf],
        ModMeta,
        InstallMode,
        &GamePaths,
        fn() -> bool,
        Limits,
        &std::sync::atomic::AtomicBool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_archives_with_limits_cancel;
    let _: fn(
        &[PathBuf],
        ModMeta,
        &GamePaths,
        fn() -> bool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_files;
    let _: fn(
        &[PathBuf],
        ModMeta,
        &GamePaths,
        fn() -> bool,
        u32,
        Option<SlotChoice>,
        InstallPermit<'_>,
    ) -> Result<SlotPlaced, InstallError> = install::install_files_in_slots;
    let _: fn(
        &Path,
        &str,
        &GamePaths,
        fn() -> bool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_local_with;
    let _: fn(
        &Path,
        &str,
        &GamePaths,
        fn() -> bool,
        &std::sync::atomic::AtomicBool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, InstallError> = install::install_local_with_cancel;
    let _: fn(&InstalledMod, fn() -> bool, InstallPermit<'_>) -> Result<(), InstallError> =
        install::uninstall_with;
    let _: fn(
        &Path,
        &InstalledMod,
        &GamePaths,
        fn() -> bool,
        InstallPermit<'_>,
    ) -> Result<Replaced, InstallError> = install::replace_local_with;
    let _: fn(&Path, &[InstalledMod], usize, Move, InstallPermit<'_>) -> Result<(), SidecarError> =
        sidecar::move_mod;
    let _: fn(&Path, &[InstalledMod], usize, u32, InstallPermit<'_>) -> Result<(), SidecarError> =
        sidecar::set_pak;
    let _: fn(
        &Path,
        &[InstalledMod],
        &[(&InstalledVpk, u32)],
        InstallPermit<'_>,
    ) -> Result<(), SidecarError> = sidecar::renumber;
    let _: fn(
        &Path,
        &[InstalledMod],
        &[usize],
        &std::collections::BTreeMap<usize, Vec<u32>>,
        InstallPermit<'_>,
    ) -> Result<Vec<sidecar::PakRenamePreview>, SidecarError> = sidecar::apply_reorder;
    let _: fn(
        &Path,
        &complock::Part,
        InstallPermit<'_>,
    ) -> std::io::Result<Option<complock::ReusedPart>> = complock::claim_reusable;
    let _: fn(
        &GamePaths,
        &AddedSource,
        &str,
        &str,
        &str,
        Option<&str>,
        Option<&str>,
        bool,
        &str,
        &Path,
        bool,
        InstallPermit<'_>,
    ) -> Result<Sidecar, RegistryError> = registry::install_registry_mod;
    let _: fn(
        &GamePaths,
        &str,
        fn() -> bool,
        fn() -> Result<(), String>,
        InstallPermit<'_>,
    ) -> Result<Backup, ResetError> = reset::reset_with;
    let _: fn(&GamePaths, &str, fn() -> bool, InstallPermit<'_>) -> Result<Sidecar, ResetError> =
        reset::restore_previous;
    let _: fn(&GamePaths, &str, InstallPermit<'_>) -> Result<(), ProfileError> =
        profiles::switch_with_permit;
    let _: fn(&GamePaths, InstallPermit<'_>) -> Result<(), ProfileError> =
        profiles::materialize_active;
}

fn shared_target_dir(core: &Path) -> Option<std::path::PathBuf> {
    let dir = core
        .parent()?
        .parent()?
        .join("target")
        .join("install-permit-check");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn find_built_shiv_core_rlib() -> Option<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let deps_dir = exe.parent()?.to_path_buf();
    let best = std::fs::read_dir(&deps_dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            name.starts_with("libshiv_core-") && name.ends_with(".rlib")
        })
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .max_by_key(|(modified, _)| *modified)?
        .1;
    Some((deps_dir, best))
}

fn check_forgotten_with_rustc(lib_rs: &Path, out_dir: &Path) -> Option<std::process::Output> {
    let (deps_dir, rlib) = find_built_shiv_core_rlib()?;
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out_meta = out_dir.join("libforgotten_lock.rmeta");
    let output = Command::new(rustc)
        .args([
            "--crate-type",
            "lib",
            "--edition",
            "2024",
            "--emit=metadata",
            "--crate-name",
            "forgotten_lock",
        ])
        .arg(lib_rs)
        .arg("-o")
        .arg(out_meta)
        .arg("--extern")
        .arg(format!("shiv_core={}", rlib.display()))
        .arg("-L")
        .arg(format!("dependency={}", deps_dir.display()))
        .output()
        .ok()?;
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if combined.contains("error[E0464]") || combined.contains("can't find crate") {
        return None;
    }
    Some(output)
}

fn check_forgotten_with_cargo(root: &Path, lib_rs: &Path, core: &Path) -> std::process::Output {
    let manifest = root.join("Cargo.toml");
    let target_dir = shared_target_dir(core).unwrap_or_else(|| root.join("target"));
    // Forward slashes: a Windows path in a TOML basic string is one
    // invalid escape after another, and cargo takes them either way.
    let core_path = core.display().to_string().replace('\\', "/");
    std::fs::write(
        &manifest,
        format!(
            "[package]\nname = \"forgotten-lock\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\nshiv-core = {{ path = \"{}\" }}\n",
            core_path
        ),
    )
    .expect("manifest");
    if let Some(lock) = core
        .parent()
        .and_then(Path::parent)
        .map(|ws| ws.join("Cargo.lock"))
        .filter(|p| p.is_file())
    {
        let _ = std::fs::copy(lock, root.join("Cargo.lock"));
    }
    let _ = lib_rs;
    Command::new("cargo")
        .args(["check", "--offline", "--manifest-path"])
        .arg(&manifest)
        .env("CARGO_TARGET_DIR", target_dir)
        .output()
        .expect("cargo check")
}

#[test]
fn forgotten_pak_change_does_not_compile() {
    let root = tempfile::tempdir().expect("tempdir");
    let src = root.path().join("src");
    std::fs::create_dir_all(&src).expect("src");
    let lib_rs = src.join("lib.rs");
    std::fs::write(&lib_rs, FORGOTTEN).expect("lib");
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = check_forgotten_with_rustc(&lib_rs, root.path())
        .unwrap_or_else(|| check_forgotten_with_cargo(root.path(), &lib_rs, core));
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "the pre-lock calls compiled. install_files, set_pak, and claim_reusable must take InstallPermit.\n{text}"
    );
    assert!(
        text.contains("InstallPermit"),
        "the error must name InstallPermit, the type that is the lock.\n{text}"
    );
    assert!(
        text.contains("install_files"),
        "8b37a9b's interchange import called install_files with no lock.\n{text}"
    );
    assert!(
        text.contains("set_pak"),
        "6c5beb5's edit dialog called set_pak with no lock.\n{text}"
    );
    assert!(
        text.contains("claim_reusable"),
        "claim_reusable renames paks and must require InstallPermit.\n{text}"
    );
    assert!(
        text.contains("next_pak") && text.contains("private"),
        "an outside crate must not call next_pak.\n{text}"
    );
}
