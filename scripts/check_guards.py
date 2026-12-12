#!/usr/bin/env python3
"""Static architecture, threading, i18n, and no-UI-tests guardrails.

Replaces `crates/shiv-rune/tests/guards.rs` and `crates/shiv-app/tests/guards.rs`
so these checks run in <0.1s without compiling or linking the GPU binary:

1. Event-loop discipline & worker guards on `shiv-rune` and `shiv-app`
   (blocking I/O, network, dialogs, `CatalogIndex::build`, `sleep`, `/// Worker body`
   calls on the event loop; `thread_local!` inside workers; sleep-polling under lock).
2. Module coverage for `crates/shiv-rune/src/main.rs` and `crates/shiv-app/src/lib.rs`.
3. Locale catalog completeness (`crates/shiv-rune/locales/app/*.json`) and
   no hardcoded English UI literals in `shiv-rune` views.
4. Zero automated tests (`#[test]`, `#[cfg(test)]`, `tests/`) in `crates/shiv-rune/`.
"""

from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

FILE_RULE = (
    "a file read or write on the event loop; move it into a spawn_worker closure "
    "(only stat-class checks may run here)"
)
INDEX_BUILD_RULE = (
    "CatalogIndex::build on the event loop; build the catalog index inside "
    "spawn_worker or a Worker-body helper"
)
DIALOG_RULE = "a file dialog on the event loop; construct and show it in a spawn_worker closure"
NETWORK_RULE = (
    "network on the event loop; the request belongs in a spawn_worker closure "
    "(ureq::Agent construction alone is fine)"
)
SLEEP_RULE = "a sleep on the event loop; a wait belongs in a spawn_worker closure or Worker-body function"
POLL_RULE = "a loop that re-checks locked state on a sleep timer; park on a Condvar instead"
WORKER_CALL_RULE = "a Worker-body helper called on the event loop; move it into a spawn_worker closure"
THREAD_LOCAL_RULE = (
    "a thread_local! accessed inside a worker region; read or mutate thread_local state "
    "only on the event loop"
)

RUNE_MODULES_UNDER_GUARD = {
    "activity",
    "boot",
    "browse",
    "clipboard",
    "complock",
    "config",
    "conflict",
    "crosshair",
    "detail_tabs",
    "i18n",
    "icons",
    "installed",
    "launch",
    "mod_cards",
    "os_theme",
    "performance",
    "prefs",
    "probe",
    "profiles",
    "repair",
    "samples",
    "settings",
    "shell",
    "state_hooks",
    "state_settings",
    "state_sources",
    "theme",
    "thumbs_pool",
    "ui_kit",
    "updater",
}
RUNE_MODULES_OUTSIDE = {"cli_runner", "scenes"}

APP_MODULES_UNDER_GUARD = {
    "builder_bridge",
    "catalog_cache",
    "changelog",
    "complock_calc",
    "game_locator",
    "ipc",
    "omarchy",
    "pack_store",
    "rpc",
    "runtime",
    "source_filter",
    "thumbs",
    "update_target",
}
APP_MODULES_OUTSIDE = {"cli", "describe", "format", "link_target", "log"}

PREFIX_RULES: dict[str, tuple[tuple[str, ...], str]] = {
    "File": (("open(", "create(", "options("), FILE_RULE),
    "OpenOptions": (("new(",), FILE_RULE),
    "TcpStream": (("connect(",), NETWORK_RULE),
    "Command": (("new(",), FILE_RULE),
    "Registry": (("load(",), FILE_RULE),
    "link": (("open_web_link(", "open_folder("), FILE_RULE),
    "settings": (("load(", "save(", "save_to("), FILE_RULE),
    "core_settings": (("load(", "save(", "save_to("), FILE_RULE),
    "activity": (("load_from(", "save_to("), FILE_RULE),
    "core_activity": (("load_from(", "save_to("), FILE_RULE),
    "steam_user": (("discover_accounts(", "discover_in_steam_dir("), FILE_RULE),
    "game": (("locate(", "running_here(", "running_at("), FILE_RULE),
    "sidecar": (("group(", "write("), FILE_RULE),
    "addons": (("list(",), FILE_RULE),
    "health": (
        (
            "check(",
            "clean_partials_with(",
            "quarantine_broken_vpks_with(",
            "list_quarantined(",
            "restore_quarantined_with(",
            "delete_quarantined_with(",
        ),
        FILE_RULE,
    ),
    "perf": (
        (
            "apply(",
            "apply_from_original(",
            "diff_from_original(",
            "restore_original(",
            "read_current(",
        ),
        FILE_RULE,
    ),
    "autoexec": (("read(", "save_commands("), FILE_RULE),
    "launch_options": (
        (
            "status(",
            "write(",
            "write_to_path(",
            "sync_before_launch(",
            "is_steam_running(",
        ),
        FILE_RULE,
    ),
    "profiles": (
        (
            "load(",
            "create(",
            "create_with_description(",
            "update(",
            "duplicate(",
            "rename(",
            "delete(",
            "switch(",
            "switch_with_permit(",
            "materialize_active(",
            "sync_active(",
            "mod_count(",
            "is_set_up(",
            "check_new_name(",
            "staging_dir(",
            "discard_staged(",
            "commit_staged(",
            "commit_staged_with_description(",
            "commit_imported_profile(",
            "inspect_profile(",
            "folder_of(",
            "profile_manifest_path(",
            "vault_disk_bytes(",
            "export_portable(",
            "export_portable_selected(",
            "export_interchange_profile(",
            "set_mod_enabled(",
            "load_profile_gameinfo(",
            "save_active_gameinfo(",
        ),
        FILE_RULE,
    ),
    "modprofile": (("read_file(", "write_file("), FILE_RULE),
    "interchange": (
        (
            "export(",
            "export_into(",
            "export_with_profile(",
            "export_into_with_profile(",
            "import(",
            "import_into(",
            "inspect(",
            "read_manifest(",
        ),
        FILE_RULE,
    ),
    "shiv_repair": (
        (
            "analyze(",
            "analyze_combined(",
            "apply(",
            "apply_with(",
            "apply_with_progress(",
            "restore_last(",
            "restore_last_with(",
            "restore_backup_by_name_with(",
            "delete_backup_with(",
            "list_backups(",
            "remove_package(",
            "remove_package_with(",
            "overlay_state(",
            "can_undo(",
            "has_package(",
            "game_build(",
            "scan(",
            "scan_with_progress(",
            "scan_file_overlaps(",
            "load_prefs(",
            "set_mod_opted_out(",
            "load_resolutions(",
            "save_resolutions(",
            "state_signature(",
        ),
        FILE_RULE,
    ),
    "source_filter": (
        ("load(", "save(", "load_gamebanana_enabled(", "save_gamebanana_enabled("),
        FILE_RULE,
    ),
    "CatalogIndex": (("build(",), INDEX_BUILD_RULE),
}

BARE_BLOCKERS = {
    "open_web_link",
    "open_folder",
    "locate_game",
    "game_running",
    "open_system_link",
    "open_system_folder",
}
SPAWN_CALLS = {"spawn_worker", "spawn_save", "spawn_open_link", "spawn_conflict"}
EVENT_LOOP_CALLS = {"upgrade_in_event_loop", "invoke_from_event_loop"}

LOCALE_IDS = ("en", "de", "nl", "fr", "es", "ru", "zh-hans", "ja")
PLURAL_SUFFIXES = (".zero", ".one", ".two", ".few", ".many", ".other")
PLACEHOLDER_RE = re.compile(r"\{([^{}]+)\}")

UI_LITERAL_TARGETS: tuple[tuple[str, int, bool], ...] = (
    ("Button::new(", 0, False),
    ("text(", 0, True),
    (".label(", 0, False),
    (".help(", 0, False),
    ("ui_kit::pill(", 0, False),
    ("ui_kit::banner(", 2, False),
    ("ui_kit::page_header(", 0, False),
    ("ui_kit::page_header(", 1, False),
    ("ui_kit::InputSpec::new(", 2, False),
    ("ui_kit::InputSpec::new_opt(", 2, False),
    ("section_box(", 0, True),
    ("meta_pair(", 0, True),
)
BRAND_ALLOWLIST = {
    "SHIV",
    "CompLock",
    "GameBanana",
    "gameinfo.gi",
    "deadlockconfig.com",
    "HoppCX",
    "jcStani",
    "Discord",
}
TECHNICAL_ACRONYMS = {"FOV"}
UI_LITERAL_SKIP_FILES = {"src/i18n.rs", "src/icons.rs", "src/probe.rs", "src/samples.rs"}
TEST_ATTR_RE = re.compile(r"#\[\s*(?:test|cfg\s*\(\s*test\s*\))\s*\]")

RUNE_REV_RE = re.compile(
    r'git\s*=\s*"https://github\.com/anomalyco/rune(?:\.git)?"[^}\n]*?rev\s*=\s*"([0-9a-fA-F]{7,40})"'
)
REQUIRED_RUNE_PATCHES = ("wgpu-hal", "naga", "winit", "sctk-adwaita", "parley_engine")
DIALOG_ROLE_RE = re.compile(r'role\("(?:alert)?dialog"\)')
DIALOG_ADHOC_SIZE_RE = re.compile(
    r'\.(?:w|h|max_w|max_h)\(\s*(?:3[89][0-9]|[4-9][0-9]{2}|[0-9]{4,})(?:\.[0-9]*)?\s*\)'
)
BACKDROP_BLUR_RE = re.compile(r'\.backdrop_blur\(')
BACKDROP_BLUR_ALLOW_FILES = {"crates/shiv-rune/src/ui_kit.rs", "crates/shiv-rune/src/settings/kit.rs"}
LOCK_IN_HEADER_RE = re.compile(
    r'\b(?:if\s+let|while\s+let|match)\b[^;{}]*\.(?:lock|read|write)\(\s*\)'
)
LET_UNDERSCORE_WRITE_RE = re.compile(r'\blet\s+_\s*=\s*write!\s*\(')
MAX_DIR_RS_FILES = 40
TAILNET_RE = re.compile(r"\b[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.ts\.net\b", re.IGNORECASE)
CGNAT_IPV4_RE = re.compile(
    r"(?<![.\d])100\.(?:6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?![.\d]|/10\b)"
)
HOME_PATH_RE = re.compile(
    r"(?:(?<![A-Za-z0-9_.-])/(?:home|Users)/|\b[A-Za-z]:(?:/|\\+)[Uu]sers(?:/|\\+))([A-Za-z0-9_][A-Za-z0-9._-]*)(?![A-Za-z0-9._$%{-])"
)
ALLOWED_HOME_USERS = {
    "demo",
    "user",
    "player",
    "runner",
    "shared",
    "public",
    "default",
    "runneradmin",
    "u",
}
FILE_SIZE_LIMIT = 1500
FILE_SIZE_RATCHET: dict[str, int] = {
    "crates/shiv-rune/src/i18n.rs": 3950,
}


@dataclass
class Finding:
    line: int
    excerpt: str
    rule: str

    def format(self, rel: str) -> str:
        return f"{rel}:{self.line}: {self.excerpt} — {self.rule}"


@dataclass
class Group:
    open: int
    close: int
    fn_body: bool = False
    loop_body: bool = False
    spawn_region: bool = False
    worker_body: bool = False
    event_loop_region: bool = False


@dataclass
class SleepSite:
    at: int
    loop_group: int | None
    scope: list[int]


@dataclass
class ScanResult:
    blockers: list[Finding] = field(default_factory=list)
    sleep_sites: list[SleepSite] = field(default_factory=list)
    lock_calls: list[int] = field(default_factory=list)
    condvar_parks: list[int] = field(default_factory=list)
    groups: list[Group] = field(default_factory=list)
    modules: list[str] = field(default_factory=list)
    worker_body_fns: set[str] = field(default_factory=set)
    fn_calls: list[tuple[int, str, bool]] = field(default_factory=list)
    thread_local_in_workers: list[Finding] = field(default_factory=list)


def _is_word_start(ch: str) -> bool:
    return ch.isalpha() or ch == "_"


def _is_word_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def _string_end(src: str, start: int) -> int:
    pos = start + 1
    n = len(src)
    while pos < n:
        ch = src[pos]
        if ch == "\\":
            pos += 2
            continue
        if ch == '"':
            return pos + 1
        pos += 1
    return n


def _finding_at(src: str, at: int, rule: str) -> Finding:
    line_num = src.count("\n", 0, at) + 1
    line_start = src.rfind("\n", 0, at) + 1
    line_end = src.find("\n", at)
    if line_end == -1:
        line_end = len(src)
    return Finding(line=line_num, excerpt=src[line_start:line_end].strip(), rule=rule)


def scan_rust(source: str) -> ScanResult:
    res = ScanResult()
    n = len(source)
    pos = 0
    stack: list[int] = []
    pending_fn_depth: int | None = None
    pending_fn_worker = False
    ignore_fn_decl_at: int | None = None
    pending_loop_depth: int | None = None
    pending_spawn = False
    pending_event_loop = False
    pending_test_depth: int | None = None
    test_groups: list[int] = []
    doc_worker = False
    doc_end: int | None = None

    def suppressing() -> bool:
        return pending_test_depth is not None or bool(test_groups)

    def on_event_loop() -> bool:
        for idx in reversed(stack):
            grp = res.groups[idx]
            if grp.event_loop_region:
                return True
            if grp.spawn_region or grp.worker_body:
                return False
        return True

    def add_blocker(at: int, rule: str) -> None:
        if on_event_loop():
            res.blockers.append(_finding_at(source, at, rule))

    def next_non_ws(from_idx: int) -> int:
        p = from_idx
        while p < n and source[p].isspace():
            p += 1
        return p

    def word_after_ws(from_idx: int) -> tuple[int, int] | None:
        p = next_non_ws(from_idx)
        if p >= n or not _is_word_start(source[p]):
            return None
        end = p + 1
        while end < n and _is_word_char(source[end]):
            end += 1
        return (p, end)

    while pos < n:
        ch = source[pos]
        if ch == "/" and pos + 1 < n and source[pos + 1] == "/":
            end = source.find("\n", pos + 2)
            if end == -1:
                end = n
            if not suppressing() and source[pos:end].startswith("///"):
                text = source[pos + 3 : end]
                wb = text.lstrip().startswith("Worker body")
                if doc_end is not None:
                    between = source[doc_end:pos]
                    if between.count("\n") <= 1 and not between.strip():
                        doc_worker = doc_worker or wb
                        doc_end = end
                    else:
                        doc_worker = wb
                        doc_end = end
                else:
                    doc_worker = wb
                    doc_end = end
            pos = end
            continue

        if ch == "/" and pos + 1 < n and source[pos + 1] == "*":
            depth = 1
            p = pos + 2
            while p < n and depth > 0:
                if source.startswith("/*", p):
                    depth += 1
                    p += 2
                elif source.startswith("*/", p):
                    depth -= 1
                    p += 2
                else:
                    p += 1
            pos = p
            continue

        if ch == '"':
            pos = _string_end(source, pos)
            continue

        if ch == "'":
            if pos + 1 < n and (
                source[pos + 1] == "\\" or (pos + 2 < n and source[pos + 2] == "'")
            ):
                p = pos + 1
                while p < n:
                    if source[p] == "\\":
                        p += 2
                    elif source[p] == "'":
                        p += 1
                        break
                    else:
                        p += 1
                pos = p
            else:
                pos += 1
            continue

        if ch == "#" and (
            source.startswith("#[", pos) or source.startswith("#![", pos)
        ):
            open_idx = pos + (1 if source[pos + 1] == "[" else 2)
            depth = 1
            p = open_idx + 1
            while p < n and depth > 0:
                if source[p] == "[":
                    depth += 1
                    p += 1
                elif source[p] == "]":
                    depth -= 1
                    p += 1
                elif source[p] == '"':
                    p = _string_end(source, p)
                else:
                    p += 1
            inner = "".join(source[open_idx + 1 : max(open_idx + 1, p - 1)].split())
            if not suppressing() and inner == "cfg(test)":
                pending_test_depth = len(stack)
                doc_end = None
                doc_worker = False
            pos = p
            continue

        if _is_word_start(ch):
            start = pos
            end = start + 1
            while end < n and _is_word_char(source[end]):
                end += 1
            word = source[start:end]
            if word in ("r", "br"):
                p = end
                while p < n and source[p] == "#":
                    p += 1
                if p < n and source[p] == '"':
                    hashes = source[end:p]
                    s = p + 1
                    while s < n:
                        if source[s] == '"' and source.startswith(hashes, s + 1):
                            pos = s + 1 + len(hashes)
                            break
                        s += 1
                    else:
                        pos = n
                    continue

            if not suppressing():
                is_decl = ignore_fn_decl_at == start
                if is_decl:
                    ignore_fn_decl_at = None
                colons = source.startswith("::", end)
                ws_after = next_non_ws(end)
                call = ws_after < n and source[ws_after] == "("
                after_dot = start > 0 and source[start - 1] == "."
                prev_colons = start >= 2 and source[start - 2 : start] == "::"

                if word == "fs" and colons:
                    rest = source[end + 2 :]
                    ident = word_after_ws(end + 2)
                    is_fs_call = (
                        ident is not None
                        and ident[0] == end + 2
                        and next_non_ws(ident[1]) < n
                        and source[next_non_ws(ident[1])] == "("
                    )
                    if is_fs_call and not rest.startswith(
                        ("metadata(", "symlink_metadata(", "try_exists(")
                    ):
                        add_blocker(start, FILE_RULE)
                elif word in PREFIX_RULES and colons:
                    prefixes, rule = PREFIX_RULES[word]
                    if source[end + 2 :].startswith(prefixes):
                        add_blocker(start, rule)
                elif word == "rfd" and colons:
                    add_blocker(start, DIALOG_RULE)
                elif word == "ureq" and colons:
                    if not source[end + 2 :].startswith("Agent"):
                        add_blocker(start, NETWORK_RULE)
                elif word in BARE_BLOCKERS and call and not after_dot and not is_decl:
                    if word in ("open_web_link", "open_folder") and prev_colons:
                        pass
                    else:
                        add_blocker(start, FILE_RULE)
                elif word == "sleep" and call:
                    loop_grp = next(
                        (i for i in reversed(stack) if res.groups[i].loop_body), None
                    )
                    res.sleep_sites.append(SleepSite(at=start, loop_group=loop_grp, scope=list(stack)))
                    add_blocker(start, SLEEP_RULE)
                elif word in SPAWN_CALLS and call:
                    pending_spawn = True
                elif word in EVENT_LOOP_CALLS and call:
                    pending_event_loop = True
                elif word == "update" and after_dot and call:
                    pending_event_loop = True
                elif word in ("loop", "while", "for"):
                    pending_loop_depth = len(stack)
                elif word == "fn":
                    ident = word_after_ws(end)
                    if ident is not None:
                        wb = doc_end is not None and doc_worker
                        doc_end = None
                        doc_worker = False
                        pending_fn_depth = len(stack)
                        pending_fn_worker = wb
                        ignore_fn_decl_at = ident[0]
                        if wb:
                            res.worker_body_fns.add(source[ident[0] : ident[1]])
                elif word == "mod":
                    ident = word_after_ws(end)
                    if ident is not None and len(stack) == 0:
                        res.modules.append(source[ident[0] : ident[1]])
                elif word in ("lock", "try_lock") and after_dot and call:
                    res.lock_calls.append(start)
                elif word in ("wait", "wait_timeout") and after_dot and call:
                    res.condvar_parks.append(start)
                elif word in ("pub", "crate", "unsafe", "async"):
                    pass
                else:
                    doc_end = None
                    doc_worker = False
                    if not colons and not after_dot and not prev_colons and call and not is_decl:
                        res.fn_calls.append((start, word, on_event_loop()))
                    elif (
                        not colons
                        and not after_dot
                        and not prev_colons
                        and not call
                        and len(word) >= 2
                        and all(c.isupper() or c == "_" or c.isdigit() for c in word)
                        and any(c.isupper() for c in word)
                        and source[end:].lstrip().startswith(".with(")
                        and not on_event_loop()
                    ):
                        res.thread_local_in_workers.append(
                            _finding_at(source, start, THREAD_LOCAL_RULE)
                        )
            pos = end
            continue

        if ch in "{([":
            depth = len(stack)
            grp = Group(open=pos, close=n)
            if ch == "{":
                if pending_fn_depth == depth:
                    grp.fn_body = True
                    grp.worker_body = pending_fn_worker
                    pending_fn_depth = None
                    pending_fn_worker = False
                if pending_loop_depth == depth:
                    grp.loop_body = True
                    pending_loop_depth = None
                if pending_test_depth == depth:
                    pending_test_depth = None
                    test_groups.append(len(res.groups))
            elif ch == "(":
                if pending_spawn:
                    grp.spawn_region = True
                    pending_spawn = False
                if pending_event_loop:
                    grp.event_loop_region = True
                    pending_event_loop = False
            idx = len(res.groups)
            res.groups.append(grp)
            stack.append(idx)
            pos += 1
            continue

        if ch in "})]":
            if stack:
                idx = stack.pop()
                res.groups[idx].close = pos
                if test_groups and test_groups[-1] == idx:
                    test_groups.pop()
            pos += 1
            continue

        if ch in ";,=":
            depth = len(stack)
            if ch == ";":
                if pending_fn_depth == depth:
                    pending_fn_depth = None
                    pending_fn_worker = False
                if pending_loop_depth == depth:
                    pending_loop_depth = None
                if pending_test_depth == depth:
                    pending_test_depth = None
                doc_end = None
                doc_worker = False
            pos += 1
            continue

        pos += 1

    return res


def check_source_guards(rel: str, source: str) -> list[str]:
    sc = scan_rust(source)
    findings = list(sc.blockers)
    for at, name, on_el in sc.fn_calls:
        if on_el and name in sc.worker_body_fns:
            findings.append(_finding_at(source, at, WORKER_CALL_RULE))
    findings.extend(sc.thread_local_in_workers)
    for site in sc.sleep_sites:
        if site.loop_group is None:
            continue
        loop_grp = sc.groups[site.loop_group]
        if any(loop_grp.open <= p < loop_grp.close for p in sc.condvar_parks):
            continue
        if any(
            sc.groups[g].open <= lk < sc.groups[g].close
            for g in site.scope
            for lk in sc.lock_calls
        ):
            findings.append(_finding_at(source, site.at, POLL_RULE))
    findings.sort(key=lambda f: f.line)
    return [f.format(rel) for f in findings]


def _collect_crate_files(crate_dir: Path, entry_rel: str, under_guard: set[str]) -> list[Path]:
    files = [crate_dir / entry_rel]
    for mod in sorted(under_guard):
        file_mod = crate_dir / "src" / f"{mod}.rs"
        dir_mod = crate_dir / "src" / mod
        if file_mod.is_file():
            files.append(file_mod)
        if dir_mod.is_dir():
            files.extend(sorted(dir_mod.rglob("*.rs")))
    return files


def check_crate_guards(
    crate_dir: Path,
    entry_rel: str,
    under_guard: set[str],
    outside: set[str],
) -> list[str]:
    errors: list[str] = []
    entry_src = (crate_dir / entry_rel).read_text(encoding="utf-8")
    declared = set(scan_rust(entry_src).modules)
    accounted = under_guard | outside
    missing = sorted(declared - accounted)
    stale = sorted(accounted - declared)
    if missing:
        errors.append(f"{crate_dir.name}/{entry_rel}: unguarded modules: {', '.join(missing)}")
    if stale:
        errors.append(f"{crate_dir.name}/{entry_rel}: stale guard modules: {', '.join(stale)}")

    for path in _collect_crate_files(crate_dir, entry_rel, under_guard):
        rel = str(path.relative_to(ROOT))
        errors.extend(check_source_guards(rel, path.read_text(encoding="utf-8")))
    return errors


def _strip_non_ui_sections(source: str) -> str:
    without_tests = source.split("#[cfg(test)]", 1)[0]
    out: list[str] = []
    rest = without_tests
    while True:
        idx = rest.find("fn seed_showcase")
        if idx == -1:
            out.append(rest)
            return "".join(out)
        out.append(rest[:idx])
        after = rest[idx:]
        open_idx = after.find("{")
        if open_idx == -1:
            return "".join(out)
        depth = 0
        end = len(after)
        for off, ch in enumerate(after[open_idx:]):
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth = max(0, depth - 1)
                if depth == 0:
                    end = open_idx + off + 1
                    break
        out.append("\n" * after[:end].count("\n"))
        rest = after[end:]


def _call_arg_slice(source: str, open_paren: int, arg_index: int) -> tuple[int, int] | None:
    pos = open_paren + 1
    n = len(source)
    depth = 1
    arg_start = pos
    current_arg = 0
    while pos < n and depth > 0:
        ch = source[pos]
        if ch == '"':
            pos = _string_end(source, pos)
            continue
        if ch in "([{":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return (arg_start, pos) if current_arg == arg_index else None
        elif ch in "]}":
            depth -= 1
        elif ch == "," and depth == 1:
            if current_arg == arg_index:
                return (arg_start, pos)
            current_arg += 1
            arg_start = pos + 1
        pos += 1
    return None


_RUST_UNICODE_ESC = re.compile(r"\\u\{([0-9a-fA-F]+)\}")
_RUST_HEX_ESC = re.compile(r"\\x([0-9a-fA-F]{2})")


def _unescape_rust_string(raw: str) -> str:
    s = _RUST_UNICODE_ESC.sub(lambda m: chr(int(m.group(1), 16)), raw)
    s = _RUST_HEX_ESC.sub(lambda m: chr(int(m.group(1), 16)), s)
    return s.replace('\\"', '"').replace("\\\\", "\\").replace("\\n", "\n").replace("\\t", "\t")


def _is_allowed_ui_literal(lit: str) -> bool:
    lit = _unescape_rust_string(lit)
    if lit in BRAND_ALLOWLIST:
        return True
    stripped: list[str] = []
    depth = 0
    for ch in lit:
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth = max(0, depth - 1)
        elif depth == 0:
            stripped.append(ch)
    words = [w for w in re.split(r"[^A-Za-z]+", "".join(stripped)) if w]
    return all(w in TECHNICAL_ACRONYMS for w in words)


def hardcoded_ui_strings(rel: str, raw: str) -> list[str]:
    stripped = _strip_non_ui_sections(raw)
    violations: list[str] = []
    for needle, arg_idx, boundary in UI_LITERAL_TARGETS:
        search_from = 0
        while True:
            found = stripped.find(needle, search_from)
            if found == -1:
                break
            search_from = found + len(needle)
            if boundary and found > 0 and (stripped[found - 1].isalnum() or stripped[found - 1] == "."):
                continue
            if stripped[:found].endswith("fn "):
                continue
            arg_span = _call_arg_slice(stripped, found + len(needle) - 1, arg_idx)
            if arg_span is None:
                continue
            arg_text = stripped[arg_span[0] : arg_span[1]]
            pos = 0
            while pos < len(arg_text):
                if arg_text.startswith(('r"', 'r#"'), pos):
                    hashes = 1 if arg_text[pos + 1] == "#" else 0
                    lit_start = pos
                    content_start = pos + 2 + hashes
                    end_marker = '"' + ("#" * hashes)
                    end_idx = arg_text.find(end_marker, content_start)
                    if end_idx == -1:
                        break
                    lit = arg_text[content_start:end_idx]
                    if not _is_allowed_ui_literal(lit):
                        line = stripped.count("\n", 0, arg_span[0] + lit_start) + 1
                        violations.append(f"{rel}:{line}: hardcoded UI literal `{lit}`")
                    pos = end_idx + len(end_marker)
                    continue
                if arg_text[pos] == '"':
                    end_idx = _string_end(arg_text, pos)
                    if not arg_text[:pos].rstrip().endswith("env!("):
                        lit = arg_text[pos + 1 : end_idx - 1]
                        if not _is_allowed_ui_literal(lit):
                            line = stripped.count("\n", 0, arg_span[0] + pos) + 1
                            violations.append(f"{rel}:{line}: hardcoded UI literal `{lit}`")
                    pos = end_idx
                    continue
                pos += 1
    return violations


def check_locales(rune_dir: Path) -> list[str]:
    errors: list[str] = []
    manifest = (rune_dir / "locales/locales.json").read_text(encoding="utf-8")
    for loc in LOCALE_IDS:
        if f'"{loc}"' not in manifest:
            errors.append(f"locales/locales.json missing locale `{loc}`")

    catalogs: dict[str, tuple[dict[str, str], dict[str, dict[str, str]]]] = {}
    for loc in LOCALE_IDS:
        rel = f"locales/app/{loc}.json"
        data = json.loads((rune_dir / rel).read_text(encoding="utf-8"))
        singular: dict[str, str] = {}
        plural: dict[str, dict[str, str]] = {}
        for k, v in data.items():
            if not isinstance(v, str) or not v.strip():
                errors.append(f"{rel}: key `{k}` must be a non-empty string")
                continue
            matched = next((s for s in PLURAL_SUFFIXES if k.endswith(s)), None)
            if matched:
                plural.setdefault(k[: -len(matched)], {})[matched[1:]] = v
            else:
                singular[k] = v
        catalogs[loc] = (singular, plural)

    en_singular, en_plural = catalogs["en"]
    for loc in LOCALE_IDS:
        singular, plural = catalogs[loc]
        if set(singular) != set(en_singular):
            missing = sorted(set(en_singular) - set(singular))
            extra = sorted(set(singular) - set(en_singular))
            errors.append(f"locales/app/{loc}.json singular key mismatch: missing={missing} extra={extra}")
            continue
        if set(plural) != set(en_plural):
            missing = sorted(set(en_plural) - set(plural))
            extra = sorted(set(plural) - set(en_plural))
            errors.append(f"locales/app/{loc}.json plural stem mismatch: missing={missing} extra={extra}")
            continue
        for k, en_val in en_singular.items():
            if sorted(PLACEHOLDER_RE.findall(singular[k])) != sorted(PLACEHOLDER_RE.findall(en_val)):
                errors.append(f"locales/app/{loc}.json placeholder mismatch for `{k}`")
        for stem, forms in plural.items():
            actual = set(forms)
            if loc == "ru":
                expected = {"one", "few", "many", "other"}
                if actual != expected:
                    errors.append(f"locales/app/{loc}.json CLDR plural mismatch for `{stem}`: {sorted(actual)}")
            elif loc in ("zh-hans", "ja"):
                if "other" not in actual or not actual.issubset({"one", "other"}):
                    errors.append(f"locales/app/{loc}.json CLDR plural mismatch for `{stem}`: {sorted(actual)}")
            else:
                if actual != {"one", "other"}:
                    errors.append(f"locales/app/{loc}.json CLDR plural mismatch for `{stem}`: {sorted(actual)}")
            for form, val in forms.items():
                en_form = "one" if form == "one" and "one" in en_plural[stem] else "other"
                if sorted(PLACEHOLDER_RE.findall(val)) != sorted(
                    PLACEHOLDER_RE.findall(en_plural[stem][en_form])
                ):
                    errors.append(f"locales/app/{loc}.json plural placeholder mismatch for `{stem}.{form}`")
    return errors


def check_no_ui_tests(rune_dir: Path) -> list[str]:
    errors: list[str] = []
    tests_dir = rune_dir / "tests"
    if tests_dir.exists():
        errors.append("crates/shiv-rune/tests/ must not exist (UI tests are disabled; verify UI live)")
    for path in sorted((rune_dir / "src").rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        for idx, line in enumerate(text.splitlines(), 1):
            if TEST_ATTR_RE.search(line):
                rel = path.relative_to(ROOT)
                errors.append(f"{rel}:{idx}: UI tests are disabled in shiv-rune (`{line.strip()}`)")
    return errors


def check_rune_rev_pin(root: Path) -> list[str]:
    manifests = [root / "Cargo.toml", *sorted((root / "crates").glob("*/Cargo.toml"))]
    found: list[tuple[str, str]] = []
    for path in manifests:
        if not path.is_file():
            continue
        rel = str(path.relative_to(root))
        for m in RUNE_REV_RE.finditer(path.read_text(encoding="utf-8")):
            found.append((rel, m.group(1)))
    if not found:
        return ["Cargo.toml: no pinned anomalyco/rune git rev found"]
    revs = sorted({rev for _, rev in found})
    if len(revs) > 1:
        details = ", ".join(f"{rel}={rev}" for rel, rev in found)
        return [f"mismatched anomalyco/rune rev pins ({len(revs)} distinct): {details}"]
    pin = revs[0]
    root_cargo = (root / "Cargo.toml").read_text(encoding="utf-8")
    errors: list[str] = []
    for crate in REQUIRED_RUNE_PATCHES:
        pat = re.compile(
            rf'^\s*{re.escape(crate)}\s*=\s*\{{[^}}\n]*git\s*=\s*"https://github\.com/anomalyco/rune(?:\.git)?"[^}}\n]*rev\s*=\s*"{re.escape(pin)}"',
            re.MULTILINE,
        )
        if not pat.search(root_cargo):
            errors.append(
                f"Cargo.toml: missing `[patch.crates-io]` pin for `{crate}` at rev `{pin}`"
            )
    return errors


def dialog_size_in_text(rel: str, raw: str) -> list[str]:
    if rel == "crates/shiv-rune/src/ui_kit.rs":
        return []
    text = raw.split("#[cfg(test)]", 1)[0]
    if not DIALOG_ROLE_RE.search(text):
        return []
    errors: list[str] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("//") or "// dialog-size: ok" in line:
            continue
        if DIALOG_ADHOC_SIZE_RE.search(line):
            errors.append(
                f"{rel}:{lineno}: use `ui_kit::DialogSize` instead of ad-hoc dialog dimensions"
            )
    return errors


def backdrop_blur_in_text(rel: str, raw: str) -> list[str]:
    if rel in BACKDROP_BLUR_ALLOW_FILES:
        return []
    text = raw.split("#[cfg(test)]", 1)[0]
    errors: list[str] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("//"):
            continue
        if BACKDROP_BLUR_RE.search(line):
            errors.append(
                f"{rel}:{lineno}: `.backdrop_blur()` is restricted to transient overlay helpers"
            )
    return errors


def lock_in_header_in_text(rel: str, raw: str) -> list[str]:
    text = raw.split("#[cfg(test)]", 1)[0]
    errors: list[str] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        code = line.split("//", 1)[0]
        if LOCK_IN_HEADER_RE.search(code):
            errors.append(
                f"{rel}:{lineno}: bind `.lock()`/`.read()`/`.write()` into a standalone `let` before `if let`/`while let`/`match`"
            )
        if LET_UNDERSCORE_WRITE_RE.search(code):
            errors.append(
                f"{rel}:{lineno}: use `write!(...).ok()` instead of `let _ = write!(...)`"
            )
    return errors


def check_ui_and_rust_hygiene(root: Path) -> list[str]:
    errors: list[str] = []
    rune_src = root / "crates/shiv-rune/src"
    if rune_src.is_dir():
        for path in sorted(rune_src.rglob("*.rs")):
            rel = str(path.relative_to(root))
            raw = path.read_text(encoding="utf-8")
            errors.extend(dialog_size_in_text(rel, raw))
            errors.extend(backdrop_blur_in_text(rel, raw))
    first_party = [
        *(root / "crates" / c / "src" for c in ("shiv-rune", "shiv-app", "shiv-core", "shiv-api")),
    ]
    repair_owned = [
        root / "crates/shiv-repair/src/lib.rs",
        root / "crates/shiv-repair/src/api.rs",
        root / "crates/shiv-repair/src/gameinfo.rs",
        root / "crates/shiv-repair/src/repair_backup.rs",
    ]
    for src_dir in first_party:
        if not src_dir.is_dir():
            continue
        for path in sorted(src_dir.rglob("*.rs")):
            rel = str(path.relative_to(root))
            errors.extend(lock_in_header_in_text(rel, path.read_text(encoding="utf-8")))
    for path in repair_owned:
        if path.is_file():
            rel = str(path.relative_to(root))
            errors.extend(lock_in_header_in_text(rel, path.read_text(encoding="utf-8")))
    return errors


def check_folder_shapes(root: Path) -> list[str]:
    errors: list[str] = []
    for crate in ("shiv-rune", "shiv-app", "shiv-core", "shiv-api", "shiv-repair"):
        src_dir = root / "crates" / crate / "src"
        if not src_dir.is_dir():
            continue
        dirs = [src_dir, *(p for p in sorted(src_dir.rglob("*")) if p.is_dir())]
        for d in dirs:
            count = sum(1 for p in d.iterdir() if p.is_file() and p.suffix == ".rs")
            if count > MAX_DIR_RS_FILES:
                rel = d.relative_to(root)
                errors.append(
                    f"{rel}: {count} `.rs` files in one directory exceeds limit {MAX_DIR_RS_FILES}"
                )
    return errors


def private_strings_in_text(rel: str, raw: str, *, strip_cfg_test: bool = False) -> list[str]:
    text = raw.split("#[cfg(test)]", 1)[0] if strip_cfg_test else raw
    errors: list[str] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        for m in TAILNET_RE.finditer(line):
            host = m.group(0)
            if not host.lower().endswith(".example.ts.net") and host.lower() != "example.ts.net":
                errors.append(f"{rel}:{lineno}: private tailnet hostname `{host}`")
        for m in CGNAT_IPV4_RE.finditer(line):
            errors.append(f"{rel}:{lineno}: private CGNAT/Tailscale IP `{m.group(0)}`")
        for m in HOME_PATH_RE.finditer(line):
            user = m.group(1)
            if user.lower() not in ALLOWED_HOME_USERS:
                errors.append(
                    f"{rel}:{lineno}: personal home path `{m.group(0)}` (use generic placeholder such as `/home/player`)"
                )
    return errors


def check_private_strings(root: Path) -> list[str]:
    errors: list[str] = []
    for crate in ("shiv-rune", "shiv-app", "shiv-core", "shiv-api"):
        src_dir = root / "crates" / crate / "src"
        if not src_dir.is_dir():
            continue
        for path in sorted(src_dir.rglob("*.rs")):
            rel = str(path.relative_to(root))
            errors.extend(
                private_strings_in_text(rel, path.read_text(encoding="utf-8"), strip_cfg_test=True)
            )
    scripts_dir = root / "scripts"
    if scripts_dir.is_dir():
        for path in sorted(scripts_dir.rglob("*")):
            if not path.is_file() or path.name == "check_guards.py" or path.name.startswith("test_"):
                continue
            if path.suffix not in (".py", ".sh", ".ps1", ".mjs", ".js", ".ts", ".json", ""):
                continue
            try:
                content = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            rel = str(path.relative_to(root))
            errors.extend(private_strings_in_text(rel, content, strip_cfg_test=False))
    return errors


def check_file_sizes(root: Path) -> list[str]:
    errors: list[str] = []
    for crate in ("shiv-rune", "shiv-app", "shiv-core", "shiv-api"):
        src_dir = root / "crates" / crate / "src"
        if not src_dir.is_dir():
            continue
        for path in sorted(src_dir.rglob("*.rs")):
            rel = str(path.relative_to(root))
            line_count = len(path.read_text(encoding="utf-8").splitlines())
            limit = FILE_SIZE_RATCHET.get(rel, FILE_SIZE_LIMIT)
            if line_count > limit:
                errors.append(
                    f"{rel}: {line_count} lines exceeds limit {limit} (split module or ratchet explicitly)"
                )
    return errors


def main() -> int:
    rune_dir = ROOT / "crates/shiv-rune"
    app_dir = ROOT / "crates/shiv-app"
    errors: list[str] = []
    errors.extend(check_crate_guards(rune_dir, "src/main.rs", RUNE_MODULES_UNDER_GUARD, RUNE_MODULES_OUTSIDE))
    errors.extend(check_crate_guards(app_dir, "src/lib.rs", APP_MODULES_UNDER_GUARD, APP_MODULES_OUTSIDE))
    errors.extend(check_locales(rune_dir))
    for path in _collect_crate_files(rune_dir, "src/main.rs", RUNE_MODULES_UNDER_GUARD):
        rel_in_crate = str(path.relative_to(rune_dir))
        if rel_in_crate in UI_LITERAL_SKIP_FILES:
            continue
        errors.extend(
            hardcoded_ui_strings(str(path.relative_to(ROOT)), path.read_text(encoding="utf-8"))
        )
    errors.extend(check_no_ui_tests(rune_dir))
    errors.extend(check_rune_rev_pin(ROOT))
    errors.extend(check_private_strings(ROOT))
    errors.extend(check_file_sizes(ROOT))
    errors.extend(check_ui_and_rust_hygiene(ROOT))
    errors.extend(check_folder_shapes(ROOT))

    if errors:
        print("guardrails check failed:", file=sys.stderr)
        for err in errors:
            print(f"  {err}", file=sys.stderr)
        return 1
    print("guardrails check passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
