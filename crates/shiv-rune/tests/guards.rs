//! Event-loop and worker threading guards for `shiv-rune`.
//!
//! **Nothing blocks the event loop.** Every file read or write, network
//! request, subprocess spawn, and file dialog runs on a worker thread. The
//! scanner reads `src/main.rs` and every controller module declared there,
//! failing on blocking I/O, network requests, file dialogs, sleeps, or calls
//! to `/// Worker body` helpers written outside:
//! 1. a `spawn_worker(...)` / `spawn_save(...)` / `spawn_open_link(...)` /
//!    `spawn_conflict(...)` call's extent, or
//! 2. a function whose doc comment opens with `Worker body`.
//!
//! Stat-class checks (`fs::metadata(`, `fs::symlink_metadata(`,
//! `fs::try_exists(`) and closing back into the UI thread via
//! `AppHandle::update(...)` remain explicit: anything inside `.update(...)`
//! runs back on the event loop and must never perform blocking work.
//!
//! **Workers park, they never poll.** A loop that re-checks shared state under
//! a lock on a `sleep` timer burns CPU while idle and must park on a `Condvar`
//! instead (`thumbs_pool::thumb_worker` is the pattern). Sleeping while
//! polling an external resource (such as `launch`'s game watcher) locks nothing
//! and is allowed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

const FILE_RULE: &str = "a file read or write on the event loop; move it into a \
                         spawn_worker closure (only stat-class checks may run here)";
const INDEX_BUILD_RULE: &str = "CatalogIndex::build on the event loop; build the catalog \
                                index inside spawn_worker or a Worker-body helper";
const DIALOG_RULE: &str = "a file dialog on the event loop; construct and show it \
                           in a spawn_worker closure";
const NETWORK_RULE: &str = "network on the event loop; the request belongs in a \
                            spawn_worker closure (Agent construction alone is fine)";
const SLEEP_RULE: &str = "a sleep on the event loop; a wait belongs in a spawn_worker \
                          closure or a Worker-body function";
const POLL_RULE: &str = "a loop that re-checks locked state on a sleep timer; \
                         park on a Condvar instead";
const WORKER_CALL_RULE: &str = "a Worker-body helper called on the event loop; move it \
                                into a spawn_worker closure";
const THREAD_LOCAL_RULE: &str = "a thread_local! accessed inside a worker region; read or \
                                 mutate thread_local state only on the event loop";

const WORKER_BODY_MARK: &str = "Worker body";
const AGENT_PREFIX: &str = "Agent";
const MAIN_FILE: &str = "src/main.rs";

/// Every module declared by `src/main.rs` inspected by the guards.
const MODULES_UNDER_GUARD: &[&str] = &[
    "activity",
    "browse",
    "clipboard",
    "complock",
    "conflict",
    "crosshair",
    "detail_tabs",
    "i18n",
    "icons",
    "installed",
    "launch",
    "os_theme",
    "performance",
    "prefs",
    "probe",
    "profiles",
    "repair",
    "samples",
    "settings",
    "shell",
    "theme",
    "thumbs_pool",
    "ui_kit",
    "updater",
];

/// `src/main.rs` modules outside the guards, each with a documented reason.
const MODULES_OUTSIDE_THE_GUARDS: &[(&str, &str)] = &[
    (
        "cli_runner",
        "headless CLI and pre-window URI handoff; runs before the GUI event loop starts and exits",
    ),
    (
        "scenes",
        "offline showcase/screenshot fixture loaders; never run on the live event loop",
    ),
];

#[derive(Debug, PartialEq)]
struct Finding {
    line: usize,
    excerpt: String,
    rule: &'static str,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {} — {}", self.line, self.excerpt, self.rule)
    }
}

fn event_loop_blockers(source: &str) -> Vec<Finding> {
    let scan = scan(source);
    let mut blockers = scan.blockers;
    for (at, name, on_event_loop) in scan.fn_calls {
        if on_event_loop && scan.worker_body_fns.contains(&name) {
            blockers.push(finding_at(source, at, WORKER_CALL_RULE));
        }
    }
    blockers.sort_by_key(|f| f.line);
    blockers
}

fn worker_thread_locals(source: &str) -> Vec<Finding> {
    scan(source).thread_local_in_workers
}

fn sleep_polls(source: &str) -> Vec<Finding> {
    let scan = scan(source);
    scan.sleep_sites
        .iter()
        .filter(|site| site.polls_locked_state(&scan))
        .map(|site| finding_at(source, site.at, POLL_RULE))
        .collect()
}

struct SleepSite {
    at: usize,
    loop_group: Option<usize>,
    scope: Vec<usize>,
}

impl SleepSite {
    fn polls_locked_state(&self, scan: &Scan) -> bool {
        let Some(&loop_group) = self.loop_group.as_ref() else {
            return false;
        };
        let loop_body = span_of(&scan.groups[loop_group]);
        if scan.condvar_parks.iter().any(|at| loop_body.contains(at)) {
            return false;
        }
        self.scope.iter().any(|&group| {
            let span = span_of(&scan.groups[group]);
            scan.lock_calls.iter().any(|at| span.contains(at))
        })
    }
}

fn span_of(group: &Group) -> std::ops::Range<usize> {
    group.open..group.close
}

struct Group {
    open: usize,
    close: usize,
    fn_body: bool,
    loop_body: bool,
    spawn_region: bool,
    worker_body: bool,
    event_loop_region: bool,
}

struct Scan {
    blockers: Vec<Finding>,
    sleep_sites: Vec<SleepSite>,
    lock_calls: Vec<usize>,
    condvar_parks: Vec<usize>,
    groups: Vec<Group>,
    modules: Vec<String>,
    worker_body_fns: BTreeSet<String>,
    fn_calls: Vec<(usize, String, bool)>,
    thread_local_in_workers: Vec<Finding>,
}

fn scan(source: &str) -> Scan {
    Walker::new(source).walk()
}

struct DocBlock {
    worker_body: bool,
    end: usize,
}

struct Walker<'s> {
    source: &'s str,
    bytes: &'s [u8],
    pos: usize,
    stack: Vec<usize>,
    scan: Scan,
    pending_fn_depth: Option<usize>,
    pending_fn_is_worker_body: bool,
    ignore_fn_decl_name_at: Option<usize>,
    pending_loop_depth: Option<usize>,
    pending_spawn: bool,
    pending_event_loop: bool,
    pending_test_item_depth: Option<usize>,
    test_item_groups: Vec<usize>,
    doc: Option<DocBlock>,
}

impl<'s> Walker<'s> {
    fn new(source: &'s str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            stack: Vec::new(),
            scan: Scan {
                blockers: Vec::new(),
                sleep_sites: Vec::new(),
                lock_calls: Vec::new(),
                condvar_parks: Vec::new(),
                groups: Vec::new(),
                modules: Vec::new(),
                worker_body_fns: BTreeSet::new(),
                fn_calls: Vec::new(),
                thread_local_in_workers: Vec::new(),
            },
            pending_fn_depth: None,
            pending_fn_is_worker_body: false,
            ignore_fn_decl_name_at: None,
            pending_loop_depth: None,
            pending_spawn: false,
            pending_event_loop: false,
            pending_test_item_depth: None,
            test_item_groups: Vec::new(),
            doc: None,
        }
    }

    fn walk(mut self) -> Scan {
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            match byte {
                b'/' if self.bytes.get(self.pos + 1) == Some(&b'/') => self.line_comment(),
                b'/' if self.bytes.get(self.pos + 1) == Some(&b'*') => self.block_comment(),
                b'"' => self.pos = string_end(self.bytes, self.pos),
                b'\'' => self.quote(),
                b'#' if self.opens_attribute() => self.attribute(),
                _ if is_word_start(byte) => self.word(),
                b'{' | b'(' | b'[' => self.open_group(byte),
                b'}' | b')' | b']' => self.close_group(),
                b';' | b',' | b'=' => {
                    self.item_terminator(byte);
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        self.scan
    }

    fn suppressing(&self) -> bool {
        self.pending_test_item_depth.is_some() || !self.test_item_groups.is_empty()
    }

    fn opens_attribute(&self) -> bool {
        self.bytes.get(self.pos + 1) == Some(&b'[')
            || (self.bytes.get(self.pos + 1) == Some(&b'!')
                && self.bytes.get(self.pos + 2) == Some(&b'['))
    }

    fn line_comment(&mut self) {
        let start = self.pos;
        let mut end = start + 2;
        while end < self.bytes.len() && self.bytes[end] != b'\n' {
            end += 1;
        }
        if !self.suppressing()
            && let Some(text) = self.source[start..end].strip_prefix("///")
        {
            self.extend_doc(text, start, end);
        }
        self.pos = end;
    }

    fn extend_doc(&mut self, text: &str, start: usize, end: usize) {
        let worker_body = text.trim_start().starts_with(WORKER_BODY_MARK);
        let contiguous = match &self.doc {
            Some(block) => {
                let between = &self.source[block.end..start];
                between.matches('\n').count() <= 1 && between.trim().is_empty()
            }
            None => false,
        };
        if contiguous && let Some(block) = self.doc.as_mut() {
            block.worker_body |= worker_body;
            block.end = end;
        } else {
            self.doc = Some(DocBlock { worker_body, end });
        }
    }

    fn block_comment(&mut self) {
        let mut depth = 1;
        let mut pos = self.pos + 2;
        while pos < self.bytes.len() && depth > 0 {
            if self.bytes[pos..].starts_with(b"/*") {
                depth += 1;
                pos += 2;
            } else if self.bytes[pos..].starts_with(b"*/") {
                depth -= 1;
                pos += 2;
            } else {
                pos += 1;
            }
        }
        self.pos = pos;
    }

    fn quote(&mut self) {
        let mut chars = self.source[self.pos + 1..].chars();
        let is_char_literal = matches!(
            (chars.next(), chars.next()),
            (Some('\\'), _) | (Some(_), Some('\''))
        );
        if !is_char_literal {
            self.pos += 1;
            return;
        }
        let mut pos = self.pos + 1;
        while pos < self.bytes.len() {
            match self.bytes[pos] {
                b'\\' => pos += 2,
                b'\'' => {
                    pos += 1;
                    break;
                }
                _ => pos += 1,
            }
        }
        self.pos = pos;
    }

    fn attribute(&mut self) {
        let open = if self.bytes[self.pos + 1] == b'[' {
            self.pos + 1
        } else {
            self.pos + 2
        };
        let mut depth = 1;
        let mut pos = open + 1;
        while pos < self.bytes.len() && depth > 0 {
            match self.bytes[pos] {
                b'[' => {
                    depth += 1;
                    pos += 1;
                }
                b']' => {
                    depth -= 1;
                    pos += 1;
                }
                b'"' => pos = string_end(self.bytes, pos),
                _ => pos += 1,
            }
        }
        self.pos = pos;
        let inner_end = pos.saturating_sub(1);
        if inner_end > open {
            let inner = &self.source[open + 1..inner_end];
            if !self.suppressing()
                && inner
                    .bytes()
                    .filter(|b| !b.is_ascii_whitespace())
                    .eq("cfg(test)".bytes())
            {
                self.pending_test_item_depth = Some(self.stack.len());
                self.doc = None;
            }
        }
    }

    fn word(&mut self) {
        let start = self.pos;
        let mut end = start + 1;
        while end < self.bytes.len() && is_word_byte(self.bytes[end]) {
            end += 1;
        }
        let word = &self.source[start..end];
        if (word == "r" || word == "br")
            && let Some(after) = self.raw_string_end(end)
        {
            self.pos = after;
            return;
        }
        if !self.suppressing() {
            self.classify_word(start, end);
        }
        self.pos = end;
    }

    fn raw_string_end(&self, from: usize) -> Option<usize> {
        let mut pos = from;
        while self.bytes.get(pos) == Some(&b'#') {
            pos += 1;
        }
        if self.bytes.get(pos) != Some(&b'"') {
            return None;
        }
        let hashes = &self.source[from..pos];
        let mut scan = pos + 1;
        while scan < self.bytes.len() {
            if self.bytes[scan] == b'"' && self.source[scan + 1..].starts_with(hashes) {
                return Some(scan + 1 + hashes.len());
            }
            scan += 1;
        }
        Some(self.bytes.len())
    }

    fn classify_word(&mut self, start: usize, end: usize) {
        let word = &self.source[start..end];
        let is_decl_name = self.ignore_fn_decl_name_at == Some(start);
        if is_decl_name {
            self.ignore_fn_decl_name_at = None;
        }
        let colons = self.bytes.get(end) == Some(&b':') && self.bytes.get(end + 1) == Some(&b':');
        let call = self.byte_after_whitespace(end) == Some(b'(');
        let after_dot = start > 0 && self.bytes[start - 1] == b'.';
        let preceded_by_colons =
            start >= 2 && self.bytes[start - 1] == b':' && self.bytes[start - 2] == b':';
        match word {
            "fs" if colons => self.file_call(start, end + 2),
            "File" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("open(")
                    || rest.starts_with("create(")
                    || rest.starts_with("options(")
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "OpenOptions" if colons => {
                if self.source[end + 2..].starts_with("new(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "TcpStream" if colons => {
                if self.source[end + 2..].starts_with("connect(") {
                    self.blocker(start, NETWORK_RULE);
                }
            }
            "Command" if colons => {
                if self.source[end + 2..].starts_with("new(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "Registry" if colons => {
                if self.source[end + 2..].starts_with("load(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "link" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("open_web_link(") || rest.starts_with("open_folder(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "open_web_link" | "open_folder"
                if call && !after_dot && !preceded_by_colons && !is_decl_name =>
            {
                self.blocker(start, FILE_RULE);
            }
            "locate_game" | "game_running" | "open_system_link" | "open_system_folder"
                if call && !after_dot && !is_decl_name =>
            {
                self.blocker(start, FILE_RULE);
            }
            "settings" | "core_settings" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("load(")
                    || rest.starts_with("save(")
                    || rest.starts_with("save_to(")
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "activity" | "core_activity" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("load_from(") || rest.starts_with("save_to(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "steam_user" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("discover_accounts(")
                    || rest.starts_with("discover_in_steam_dir(")
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "game" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("locate(")
                    || rest.starts_with("running_here(")
                    || rest.starts_with("running_at(")
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "sidecar" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("group(") || rest.starts_with("write(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "addons" if colons => {
                if self.source[end + 2..].starts_with("list(") {
                    self.blocker(start, FILE_RULE);
                }
            }
            "health" if colons => {
                let rest = &self.source[end + 2..];
                if [
                    "check(",
                    "clean_partials_with(",
                    "quarantine_broken_vpks_with(",
                    "list_quarantined(",
                    "restore_quarantined_with(",
                    "delete_quarantined_with(",
                ]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "perf" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("apply(")
                    || rest.starts_with("restore_original(")
                    || rest.starts_with("read_current(")
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "profiles" if colons => {
                let rest = &self.source[end + 2..];
                if [
                    "load(",
                    "create(",
                    "create_with_description(",
                    "update(",
                    "duplicate(",
                    "rename(",
                    "delete(",
                    "switch(",
                    "mod_count(",
                    "is_set_up(",
                    "check_new_name(",
                    "staging_dir(",
                    "commit_staged(",
                    "commit_staged_with_description(",
                    "inspect_profile(",
                    "folder_of(",
                ]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "interchange" if colons => {
                let rest = &self.source[end + 2..];
                if [
                    "export(",
                    "export_into(",
                    "export_with_profile(",
                    "export_into_with_profile(",
                    "import(",
                    "import_into(",
                    "inspect(",
                    "read_manifest(",
                ]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "shiv_repair" if colons => {
                let rest = &self.source[end + 2..];
                if [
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
                ]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "source_filter" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("load(")
                    || rest.starts_with("save(")
                    || rest.starts_with("load_gamebanana_enabled(")
                    || rest.starts_with("save_gamebanana_enabled(")
                {
                    self.blocker(start, FILE_RULE);
                }
            }
            "CatalogIndex" if colons => {
                if self.source[end + 2..].starts_with("build(") {
                    self.blocker(start, INDEX_BUILD_RULE);
                }
            }
            "rfd" if colons => self.blocker(start, DIALOG_RULE),
            "ureq" if colons => {
                if !self.source[end + 2..].starts_with(AGENT_PREFIX) {
                    self.blocker(start, NETWORK_RULE);
                }
            }
            "sleep" if call => {
                self.record_sleep(start);
                self.blocker(start, SLEEP_RULE);
            }
            "spawn_worker" | "spawn_save" | "spawn_open_link" | "spawn_conflict" if call => {
                self.pending_spawn = true;
            }
            "upgrade_in_event_loop" | "invoke_from_event_loop" if call => {
                self.pending_event_loop = true;
            }
            "update" if after_dot && call => {
                self.pending_event_loop = true;
            }
            "loop" | "while" | "for" => self.pending_loop_depth = Some(self.stack.len()),
            "fn" => self.declare_fn(end),
            "mod" => self.record_module(end),
            "lock" | "try_lock" if after_dot && call => self.scan.lock_calls.push(start),
            "wait" | "wait_timeout" if after_dot && call => self.scan.condvar_parks.push(start),
            "pub" | "crate" | "unsafe" | "async" => {}
            _ => {
                self.doc = None;
                if !colons && !after_dot && !preceded_by_colons && call && !is_decl_name {
                    self.scan
                        .fn_calls
                        .push((start, word.to_owned(), self.on_event_loop()));
                } else if !colons
                    && !after_dot
                    && !preceded_by_colons
                    && !call
                    && word.len() >= 2
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
                    && word.bytes().any(|b| b.is_ascii_uppercase())
                    && self.source[end..].trim_start().starts_with(".with(")
                    && !self.on_event_loop()
                {
                    self.scan.thread_local_in_workers.push(finding_at(
                        self.source,
                        start,
                        THREAD_LOCAL_RULE,
                    ));
                }
            }
        }
    }

    fn file_call(&mut self, start: usize, after: usize) {
        let call = &self.source[after..];
        let stat_class = call.starts_with("metadata(")
            || call.starts_with("symlink_metadata(")
            || call.starts_with("try_exists(");
        if !stat_class {
            self.blocker(start, FILE_RULE);
        }
    }

    fn on_event_loop(&self) -> bool {
        for &index in self.stack.iter().rev() {
            let group = &self.scan.groups[index];
            if group.event_loop_region {
                return true;
            }
            if group.spawn_region || group.worker_body {
                return false;
            }
        }
        true
    }

    fn blocker(&mut self, at: usize, rule: &'static str) {
        if self.on_event_loop() {
            self.scan.blockers.push(finding_at(self.source, at, rule));
        }
    }

    fn declare_fn(&mut self, end: usize) {
        let Some((name_start, name_end)) = self.word_after_whitespace(end) else {
            return;
        };
        let worker_body = self.doc.as_ref().is_some_and(|block| block.worker_body);
        self.doc = None;
        self.pending_fn_depth = Some(self.stack.len());
        self.pending_fn_is_worker_body = worker_body;
        self.ignore_fn_decl_name_at = Some(name_start);
        if worker_body {
            self.scan
                .worker_body_fns
                .insert(self.source[name_start..name_end].to_owned());
        }
    }

    fn record_module(&mut self, end: usize) {
        let Some((name_start, name_end)) = self.word_after_whitespace(end) else {
            return;
        };
        let mut pos = name_end;
        while pos < self.bytes.len() && self.bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if self.bytes.get(pos) == Some(&b';') {
            self.scan
                .modules
                .push(self.source[name_start..name_end].to_owned());
        }
    }

    fn record_sleep(&mut self, at: usize) {
        let loop_group = self
            .stack
            .iter()
            .rev()
            .copied()
            .find(|&group| self.scan.groups[group].loop_body);
        let scope = match self
            .stack
            .iter()
            .rposition(|&group| self.scan.groups[group].fn_body)
        {
            Some(fn_at) => self.stack[fn_at..].to_vec(),
            None => self.stack.clone(),
        };
        self.scan.sleep_sites.push(SleepSite {
            at,
            loop_group,
            scope,
        });
    }

    fn byte_after_whitespace(&self, from: usize) -> Option<u8> {
        let mut pos = from;
        while pos < self.bytes.len() && self.bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        self.bytes.get(pos).copied()
    }

    fn word_after_whitespace(&self, from: usize) -> Option<(usize, usize)> {
        let mut pos = from;
        while pos < self.bytes.len() && self.bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= self.bytes.len() || !is_word_start(self.bytes[pos]) {
            return None;
        }
        let start = pos;
        while pos < self.bytes.len() && is_word_byte(self.bytes[pos]) {
            pos += 1;
        }
        Some((start, pos))
    }

    fn open_group(&mut self, kind: u8) {
        let depth = self.stack.len();
        let fn_body = kind == b'{' && self.pending_fn_depth == Some(depth);
        if fn_body {
            self.pending_fn_depth = None;
        }
        let loop_body = kind == b'{' && self.pending_loop_depth == Some(depth);
        if loop_body {
            self.pending_loop_depth = None;
        }
        let worker_body = fn_body && self.pending_fn_is_worker_body;
        if worker_body {
            self.pending_fn_is_worker_body = false;
        }
        let spawn_region = kind == b'(' && self.pending_spawn;
        self.pending_spawn = false;
        let event_loop_region = kind == b'(' && self.pending_event_loop;
        self.pending_event_loop = false;
        if kind == b'{' && self.pending_test_item_depth == Some(depth) {
            self.pending_test_item_depth = None;
            self.test_item_groups.push(self.scan.groups.len());
            self.doc = None;
        }
        let index = self.scan.groups.len();
        self.scan.groups.push(Group {
            open: self.pos,
            close: self.bytes.len(),
            fn_body,
            loop_body,
            spawn_region,
            worker_body,
            event_loop_region,
        });
        self.stack.push(index);
        self.pos += 1;
    }

    fn close_group(&mut self) {
        if let Some(index) = self.stack.pop() {
            let group = &mut self.scan.groups[index];
            group.close = self.pos;
            if self.test_item_groups.contains(&index) {
                self.test_item_groups.retain(|&at| at != index);
                self.doc = None;
            }
        }
        self.pos += 1;
    }

    fn item_terminator(&mut self, byte: u8) {
        if self.pending_test_item_depth == Some(self.stack.len()) {
            self.pending_test_item_depth = None;
            self.doc = None;
        }
        if byte == b';' {
            self.pending_fn_depth = None;
            self.pending_loop_depth = None;
        }
    }
}

fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn string_end(bytes: &[u8], open: usize) -> usize {
    let mut pos = open + 1;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos += 2,
            b'"' => return pos + 1,
            _ => pos += 1,
        }
    }
    pos
}

fn finding_at(source: &str, at: usize, rule: &'static str) -> Finding {
    let line = 1 + source[..at].matches('\n').count();
    let line_start = source[..at].rfind('\n').map_or(0, |at| at + 1);
    let line_end = source[at..]
        .find('\n')
        .map_or(source.len(), |offset| at + offset);
    Finding {
        line,
        excerpt: source[line_start..line_end].trim().to_owned(),
        rule,
    }
}

fn read_controller(path: &str) -> String {
    let full = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("could not read {path}: {e}"))
}

fn collect_rs_recursive(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_recursive(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
}

fn controller_files() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![MAIN_FILE.to_owned()];
    for module in MODULES_UNDER_GUARD {
        let flat = format!("src/{module}.rs");
        let dir = root.join(format!("src/{module}"));
        if root.join(&flat).is_file() {
            files.push(flat);
        } else if dir.is_dir() {
            let mut sub = Vec::new();
            collect_rs_recursive(root, &dir, &mut sub);
            assert!(
                !sub.is_empty(),
                "guarded module directory src/{module}/ contains no .rs files"
            );
            files.extend(sub);
        } else {
            panic!("guarded module {module} has neither {flat} nor src/{module}/");
        }
    }
    files.sort();
    files.dedup();
    files
}

const LAWFUL_CONTROLLER: &str = r##"
use std::path::PathBuf;

fn install_clicked(path: &PathBuf, out: PathBuf) {
    if !path.is_file() {
        return;
    }
    let size = std::fs::metadata(path).map(|m| m.len());
    let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
    spawn_worker(
        "shiv-install",
        move || std::fs::read(path).and_then(|bytes| std::fs::write(&out, bytes)),
        move |result| {
            let _ = result;
        },
    );
    let note = r#"{ "guarded": "fs:: read_to_string( rfd:: ureq:: sleep(" }"#;
    let _ = (size, agent, note);
    // std::thread::sleep( inside a comment is only a comment.
}
"##;

const BLOCKING_CONTROLLER: &str = r#"
fn refresh_clicked(path: &Path, flag: &Path) {
    let text = std::fs::read_to_string(path);
    rfd::FileDialog::new().pick_file();
    ureq::get("https://example.invalid").call();
    std::thread::sleep(std::time::Duration::from_secs(2));
    while std::fs::read_to_string(flag).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = text;
}
"#;

const POLLING_QUEUE_WORKER: &str = r#"
fn thumb_worker(shared: &(Mutex<ThumbQueue>, Condvar)) {
    loop {
        let url = {
            let mut q = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(url) = q.pending.pop_back() {
                    break url;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        fetch(&url);
    }
}
"#;

const PARKING_QUEUE_WORKER: &str = r#"
fn thumb_worker(shared: &(Mutex<ThumbQueue>, Condvar)) {
    loop {
        let url = {
            let mut q = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(url) = q.pending.pop_back() {
                    break url;
                }
                q = shared.1.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
        };
        fetch(&url);
    }
}
"#;

const WORKER_BODY_WATCHING_THE_WORLD: &str = r#"
/// Worker body: wait for the game process, then report it.
fn watch_game(poll: Duration) -> bool {
    loop {
        if game_running() {
            return true;
        }
        std::thread::sleep(poll);
    }
}
"#;

const WORKER_BODY_POLLING_A_QUEUE: &str = r#"
/// Worker body: handle the queue.
fn queue_worker(shared: &Mutex<Vec<String>>) {
    loop {
        match shared.lock().unwrap().pop() {
            Some(url) => handle(&url),
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}
"#;

const TEST_CODE_FAKES_BLOCKERS: &str = r#"
#[cfg(test)]
mod tests {
    #[test]
    fn a_slow_gate() {
        std::fs::write("gate", b"1").unwrap();
        loop {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
fn helper_with_a_dialog() {
    rfd::FileDialog::new().pick_file();
    std::thread::sleep(Duration::from_secs(1));
}
"#;

#[test]
fn the_event_loop_guard_names_every_planted_blocker() {
    let blockers = event_loop_blockers(BLOCKING_CONTROLLER);
    let per_rule = |rule| blockers.iter().filter(|f| f.rule == rule).count();
    assert_eq!(per_rule(FILE_RULE), 2, "{blockers:?}");
    assert_eq!(per_rule(DIALOG_RULE), 1, "{blockers:?}");
    assert_eq!(per_rule(NETWORK_RULE), 1, "{blockers:?}");
    assert_eq!(per_rule(SLEEP_RULE), 2, "{blockers:?}");
    assert_eq!(blockers.len(), 6, "{blockers:?}");
    for planted in ["read_to_string", "FileDialog", "ureq::get", "thread::sleep"] {
        assert!(
            blockers.iter().any(|f| f.excerpt.contains(planted)),
            "the guard missed {planted}: {blockers:?}"
        );
    }
}

#[test]
fn lawful_controller_code_passes_both_guards() {
    assert!(
        event_loop_blockers(LAWFUL_CONTROLLER).is_empty(),
        "{:?}",
        event_loop_blockers(LAWFUL_CONTROLLER)
    );
    assert!(sleep_polls(LAWFUL_CONTROLLER).is_empty());
}

#[test]
fn a_queue_rechecked_on_a_timer_is_flagged_as_a_poll() {
    let polls = sleep_polls(POLLING_QUEUE_WORKER);
    assert_eq!(polls.len(), 1, "{polls:?}");
    assert!(polls[0].excerpt.contains("sleep"), "{polls:?}");
}

#[test]
fn a_worker_body_may_wait_on_the_world_but_never_poll_a_lock() {
    assert!(sleep_polls(PARKING_QUEUE_WORKER).is_empty());
    assert!(event_loop_blockers(WORKER_BODY_WATCHING_THE_WORLD).is_empty());
    assert!(sleep_polls(WORKER_BODY_WATCHING_THE_WORLD).is_empty());
    assert!(event_loop_blockers(WORKER_BODY_POLLING_A_QUEUE).is_empty());
    assert_eq!(sleep_polls(WORKER_BODY_POLLING_A_QUEUE).len(), 1);
}

#[test]
fn cfg_test_items_are_outside_the_guards() {
    assert!(event_loop_blockers(TEST_CODE_FAKES_BLOCKERS).is_empty());
    assert!(sleep_polls(TEST_CODE_FAKES_BLOCKERS).is_empty());
}

#[test]
fn every_module_main_declares_is_under_the_guards() {
    let main_source = read_controller(MAIN_FILE);
    let main_scan = scan(&main_source);
    let declared: BTreeSet<&str> = main_scan.modules.iter().map(String::as_str).collect();
    let under_guard: BTreeSet<_> = MODULES_UNDER_GUARD.iter().copied().collect();
    let outside: BTreeSet<_> = MODULES_OUTSIDE_THE_GUARDS
        .iter()
        .map(|(module, _)| *module)
        .collect();
    let unguarded: Vec<_> = declared.difference(&under_guard).cloned().collect();
    let unexplained: Vec<_> = unguarded
        .iter()
        .filter(|module| !outside.contains(*module))
        .cloned()
        .collect();
    assert!(
        unexplained.is_empty(),
        "main.rs declares modules the guards do not read: {unexplained:?}; \
         add them to MODULES_UNDER_GUARD, or to MODULES_OUTSIDE_THE_GUARDS \
         with a reason"
    );
    let unknown: Vec<_> = under_guard.difference(&declared).cloned().collect();
    assert!(
        unknown.is_empty(),
        "the guards read modules main.rs does not declare: {unknown:?}"
    );
    let stale: Vec<_> = outside.difference(&declared).cloned().collect();
    assert!(
        stale.is_empty(),
        "recorded exceptions that main.rs no longer declares: {stale:?}"
    );
}

#[test]
fn planted_offenses_in_real_controllers_are_caught() {
    const CANARY: &str = "\nfn shiv_guard_canary(queue: &Mutex<Vec<String>>) {\n    \
                          let _ = std::fs::read_to_string(\"x\");\n    loop {\n        \
                          if queue.lock().unwrap().pop().is_none() {\n            \
                          std::thread::sleep(Duration::from_millis(5));\n        }\n    }\n}\n";
    for file in [MAIN_FILE, "src/browse/mod.rs", "src/browse/worker.rs"] {
        let source = format!("{}{}", read_controller(file), CANARY);
        let blockers = event_loop_blockers(&source);
        assert_eq!(blockers.len(), 2, "{file}: {blockers:?}");
        assert!(
            blockers
                .iter()
                .any(|f| f.rule == FILE_RULE && f.excerpt.contains("read_to_string")),
            "{file}: {blockers:?}"
        );
        assert!(
            blockers
                .iter()
                .any(|f| f.rule == SLEEP_RULE && f.excerpt.contains("sleep")),
            "{file}: {blockers:?}"
        );
        let polls = sleep_polls(&source);
        assert_eq!(polls.len(), 1, "{file}: {polls:?}");
    }
}

#[test]
fn controller_code_blocks_nothing_on_the_event_loop() {
    let mut blockers = Vec::new();
    for file in controller_files() {
        let source = read_controller(&file);
        for finding in event_loop_blockers(&source) {
            blockers.push(format!("{file}: {finding}"));
        }
    }
    assert!(
        blockers.is_empty(),
        "blocking calls on the event loop:\n{}",
        blockers.join("\n")
    );
}

#[test]
fn controller_workers_never_poll_locked_state() {
    let mut polls = Vec::new();
    for file in controller_files() {
        let source = read_controller(&file);
        for finding in sleep_polls(&source) {
            polls.push(format!("{file}: {finding}"));
        }
    }
    assert!(
        polls.is_empty(),
        "workers polling locked state on a timer:\n{}",
        polls.join("\n")
    );
}

#[test]
fn guards_catch_blockers_inside_handle_update_and_registry_io() {
    let bad = r#"
        fn handler(handle: AppHandle<State>) {
            spawn_worker("w", || {
                let _ = fs::read("ok_in_worker");
            }, move |_| {
                handle.update(move |_, _| {
                    let _ = fs::read("bad_in_event_loop");
                    let _ = Registry::load(&paths);
                    let _ = File::open("bad");
                    let _ = Command::new("bad");
                    spawn_worker("nested", || {
                        let _ = fs::read("ok_in_nested_worker");
                    }, |_| {});
                });
            });
        }
    "#;
    let blockers = event_loop_blockers(bad);
    assert_eq!(blockers.len(), 4, "{blockers:?}");
    assert!(
        blockers
            .iter()
            .any(|f| f.excerpt.contains("bad_in_event_loop"))
    );
    assert!(
        blockers
            .iter()
            .any(|f| f.excerpt.contains("Registry::load"))
    );
    assert!(blockers.iter().any(|f| f.excerpt.contains("File::open")));
    assert!(blockers.iter().any(|f| f.excerpt.contains("Command::new")));
}

#[test]
fn controller_workers_never_access_thread_locals() {
    let mut violations = Vec::new();
    for file in controller_files() {
        let source = read_controller(&file);
        for finding in worker_thread_locals(&source) {
            violations.push(format!("{file}: {finding}"));
        }
    }
    assert!(
        violations.is_empty(),
        "thread_local! accesses inside workers:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guards_catch_blocking_wrappers_and_worker_body_calls_on_event_loop() {
    let bad = r#"
        /// Worker body: helper off the event loop.
        fn helper_io() {}

        fn ui_handler() {
            helper_io();
            let _ = link::open_web_link("https://example.com");
            let _ = settings::save(&s);
            let _ = steam_user::discover_accounts();
            let _ = game::locate();
            let _ = sidecar::group(&addons);
            let _ = addons::list(&addons);
            let _ = health::check(&paths);
            let _ = perf::apply(&paths, &entries);
            let _ = profiles::load(&paths);
            let _ = profiles::switch(&paths, "default");
            let _ = interchange::import_into(&b, &a, &paths, || false, &|_| None);
            let _ = source_filter::load();
            let _ = File::options().read(true).open("x");
            let _ = OpenOptions::new().write(true).open("x");
            let _ = TcpStream::connect("127.0.0.1:80");
        }
    "#;
    let blockers = event_loop_blockers(bad);
    assert_eq!(blockers.len(), 16, "{blockers:?}");
    assert!(
        blockers
            .iter()
            .any(|f| f.rule == WORKER_CALL_RULE && f.excerpt.contains("helper_io"))
    );

    let lawful = r#"
        /// Worker body: helper taking a function-pointer param.
        fn worker_with_fn_ptr(lens: fn(&mut State) -> &mut UiState) {
            let _ = lens;
            let _ = fs::read("ok_inside_worker");
        }

        /// Worker body: helper off the event loop.
        fn helper_io() {
            let _ = core_settings::save(&s);
            let _ = sidecar::group(&addons);
        }

        fn ui_handler(writer: &SerialWriter) {
            writer.spawn_save("w", || {
                helper_io();
                worker_with_fn_ptr(|_| unreachable!());
                Ok(())
            }, |_| {});
            spawn_open_link("l", "https://example.com".into(), opener, |_| {});
        }
    "#;
    assert!(
        event_loop_blockers(lawful).is_empty(),
        "{:?}",
        event_loop_blockers(lawful)
    );
}

#[test]
fn guards_catch_thread_local_access_in_workers() {
    let bad = r#"
        fn ui_handler() {
            spawn_worker("w", || {
                STATE.with(|s| *s.borrow_mut() = None);
            }, |res| {
                handle.update(move |_, _| {
                    STATE.with(|s| { let _ = s.borrow(); });
                });
            });
        }
    "#;
    let hits = worker_thread_locals(bad);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].excerpt.contains("STATE.with"));
}

#[test]
fn every_rs_file_under_src_is_guarded() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut all_src = Vec::new();
    collect_rs_recursive(root, &root.join("src"), &mut all_src);
    all_src.sort();

    let mut allowed: BTreeSet<String> = controller_files().into_iter().collect();
    for (outside, _) in MODULES_OUTSIDE_THE_GUARDS {
        let flat = format!("src/{outside}.rs");
        let dir = root.join(format!("src/{outside}"));
        if root.join(&flat).is_file() {
            allowed.insert(flat);
        } else if dir.is_dir() {
            let mut sub = Vec::new();
            collect_rs_recursive(root, &dir, &mut sub);
            allowed.extend(sub);
        }
    }

    let unguarded: Vec<_> = all_src
        .into_iter()
        .filter(|path| !allowed.contains(path))
        .collect();
    assert!(
        unguarded.is_empty(),
        "source files under src/ missing from MODULES_UNDER_GUARD / MODULES_OUTSIDE_THE_GUARDS: {unguarded:?}"
    );
}

#[test]
fn guards_catch_catalog_index_build_on_event_loop() {
    let bad = r#"
        fn ui_refresh(catalog: &[ModDto]) {
            let _ = CatalogIndex::build(catalog);
        }
    "#;
    let blockers = event_loop_blockers(bad);
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    assert_eq!(blockers[0].rule, INDEX_BUILD_RULE);

    let lawful = r#"
        /// Worker body: builds the catalog index off the UI thread.
        fn build_worker(catalog: &[ModDto]) -> CatalogIndex {
            CatalogIndex::build(catalog)
        }

        fn trigger_refresh(catalog: Vec<ModDto>) {
            spawn_worker("idx", move || build_worker(&catalog), |_| {});
        }
    "#;
    assert!(
        event_loop_blockers(lawful).is_empty(),
        "{:?}",
        event_loop_blockers(lawful)
    );
}

#[test]
fn main_sets_windows_gui_subsystem_in_release() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"))
        .expect("read src/main.rs");
    assert!(
        src.contains(r#"windows_subsystem = "windows""#),
        "src/main.rs must set windows_subsystem = \"windows\" so Windows release builds do not spawn a console window (issue #8)"
    );
}

#[derive(Clone, Copy)]
struct JsonCursor<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    const fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            src,
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8, ctx: &str) {
        self.skip_ws();
        let actual = self.bytes.get(self.pos).copied();
        assert_eq!(
            actual,
            Some(expected),
            "{ctx}: expected `{}` at byte {}",
            expected as char,
            self.pos
        );
        self.pos += 1;
    }

    fn parse_string(&mut self, ctx: &str) -> String {
        self.skip_ws();
        assert_eq!(
            self.bytes.get(self.pos).copied(),
            Some(b'"'),
            "{ctx}: expected string at byte {}",
            self.pos
        );
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return out;
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .unwrap_or_else(|| panic!("{ctx}: unterminated escape at {}", self.pos));
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = self
                            .src
                            .get(self.pos..self.pos + 4)
                            .unwrap_or_else(|| panic!("{ctx}: short \\uXXXX at {}", self.pos));
                        let cp = u32::from_str_radix(hex, 16)
                            .unwrap_or_else(|e| panic!("{ctx}: bad \\u{hex}: {e}"));
                        let ch = char::from_u32(cp)
                            .unwrap_or_else(|| panic!("{ctx}: invalid codepoint {cp}"));
                        out.push(ch);
                        self.pos += 4;
                    }
                    other => panic!("{ctx}: unsupported escape \\{}", other as char),
                }
                continue;
            }
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .unwrap_or_else(|| panic!("{ctx}: invalid UTF-8 at {}", self.pos));
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        panic!("{ctx}: unterminated string literal");
    }
}

fn parse_flat_json_object(src: &str, ctx: &str) -> BTreeMap<String, String> {
    let mut cur = JsonCursor::new(src);
    cur.expect_byte(b'{', ctx);
    cur.skip_ws();
    let mut map = BTreeMap::new();
    if cur.bytes.get(cur.pos) == Some(&b'}') {
        cur.pos += 1;
        cur.skip_ws();
        assert_eq!(cur.pos, cur.bytes.len(), "{ctx}: trailing content");
        return map;
    }
    loop {
        let key = cur.parse_string(ctx);
        cur.expect_byte(b':', ctx);
        let val = cur.parse_string(ctx);
        assert!(
            map.insert(key.clone(), val).is_none(),
            "{ctx}: duplicate key `{key}`"
        );
        cur.skip_ws();
        match cur.bytes.get(cur.pos).copied() {
            Some(b',') => cur.pos += 1,
            Some(b'}') => {
                cur.pos += 1;
                break;
            }
            other => panic!(
                "{ctx}: expected `,` or `}}` at byte {}, got {other:?}",
                cur.pos
            ),
        }
    }
    cur.skip_ws();
    assert_eq!(
        cur.pos,
        cur.bytes.len(),
        "{ctx}: trailing content after `}}`"
    );
    map
}

fn extract_placeholders(value: &str) -> BTreeSet<String> {
    let mut vars = BTreeSet::new();
    let mut rest = value;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .unwrap_or_else(|| panic!("unclosed placeholder in `{value}`"));
        vars.insert(after[..end].to_owned());
        rest = &after[end + 2..];
    }
    vars
}

fn split_locale_entries(
    entries: &BTreeMap<String, String>,
) -> (
    BTreeMap<String, String>,
    BTreeMap<String, BTreeMap<String, String>>,
) {
    let mut singular = BTreeMap::new();
    let mut plural: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (k, v) in entries {
        assert!(
            !v.trim().is_empty(),
            "empty translation value for key `{k}`"
        );
        let split = ["one", "few", "many", "other"]
            .into_iter()
            .find_map(|sfx| k.strip_suffix(&format!(".{sfx}")).map(|stem| (stem, sfx)));
        if let Some((stem, sfx)) = split {
            plural
                .entry(stem.to_owned())
                .or_default()
                .insert(sfx.to_owned(), v.clone());
        } else {
            singular.insert(k.clone(), v.clone());
        }
    }
    (singular, plural)
}

#[test]
fn locale_catalogs_have_complete_keys_matching_placeholders_and_non_empty_values() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest_raw = std::fs::read_to_string(root.join("locales/locales.json"))
        .expect("read locales/locales.json");
    assert!(
        manifest_raw.contains("\"en\""),
        "locales.json must list `en`"
    );

    let locale_ids = ["en", "de", "nl", "fr", "es", "ru", "zh-hans", "ja"];
    for id in locale_ids {
        assert!(
            manifest_raw.contains(&format!("\"{id}\"")),
            "locales/locales.json missing locale `{id}`"
        );
    }

    let mut catalogs = BTreeMap::new();
    for id in locale_ids {
        let rel = format!("locales/app/{id}.json");
        let text =
            std::fs::read_to_string(root.join(&rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"));
        let parsed = parse_flat_json_object(&text, &rel);
        catalogs.insert(id, split_locale_entries(&parsed));
    }

    let (en_singular, en_plural) = &catalogs["en"];
    for id in locale_ids {
        let (singular, plural) = &catalogs[id];
        let singular_keys: BTreeSet<_> = singular.keys().cloned().collect();
        let en_singular_keys: BTreeSet<_> = en_singular.keys().cloned().collect();
        assert_eq!(
            singular_keys, en_singular_keys,
            "singular key mismatch for locale `{id}` vs `en`"
        );

        let plural_stems: BTreeSet<_> = plural.keys().cloned().collect();
        let en_plural_stems: BTreeSet<_> = en_plural.keys().cloned().collect();
        assert_eq!(
            plural_stems, en_plural_stems,
            "plural stem mismatch for locale `{id}` vs `en`"
        );

        for (k, en_val) in en_singular {
            assert_eq!(
                extract_placeholders(&singular[k]),
                extract_placeholders(en_val),
                "placeholder mismatch for `{id}` key `{k}`"
            );
        }

        for (stem, forms) in plural {
            let actual_forms: BTreeSet<&str> = forms.keys().map(String::as_str).collect();
            match id {
                "ru" => assert_eq!(
                    actual_forms,
                    ["few", "many", "one", "other"].into_iter().collect(),
                    "CLDR plural form mismatch for `ru` stem `{stem}`"
                ),
                "zh-hans" | "ja" => {
                    let allowed: BTreeSet<&str> = ["one", "other"].into_iter().collect();
                    assert!(
                        actual_forms.contains("other") && actual_forms.is_subset(&allowed),
                        "CLDR plural form mismatch for `{id}` stem `{stem}`: {actual_forms:?}"
                    );
                }
                _ => assert_eq!(
                    actual_forms,
                    ["one", "other"].into_iter().collect(),
                    "CLDR plural form mismatch for `{id}` stem `{stem}`"
                ),
            }
            for (form, val) in forms {
                let en_form = if form == "one" && en_plural[stem].contains_key("one") {
                    "one"
                } else {
                    "other"
                };
                assert_eq!(
                    extract_placeholders(val),
                    extract_placeholders(&en_plural[stem][en_form]),
                    "plural placeholder mismatch for `{id}` stem `{stem}.{form}`"
                );
            }
        }
    }
}

fn strip_non_ui_sections(source: &str) -> String {
    let without_tests = source.split("#[cfg(test)]").next().unwrap_or(source);
    let mut out = String::with_capacity(without_tests.len());
    let mut rest = without_tests;
    while let Some(idx) = rest.find("fn seed_showcase") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let Some(open) = after.find('{') else {
            return out;
        };
        let mut depth = 0_usize;
        let mut end = after.len();
        for (off, ch) in after[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = open + off + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        for _ in after[..end].matches('\n') {
            out.push('\n');
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn call_arg_slice(source: &str, open_paren: usize, arg_index: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = open_paren + 1;
    let mut depth = 1_usize;
    let mut arg_start = pos;
    let mut current_arg = 0_usize;
    while pos < bytes.len() && depth > 0 {
        match bytes[pos] {
            b'"' => {
                pos += 1;
                while pos < bytes.len() {
                    if bytes[pos] == b'\\' {
                        pos += 2;
                        continue;
                    }
                    if bytes[pos] == b'"' {
                        pos += 1;
                        break;
                    }
                    pos += 1;
                }
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                pos += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return (current_arg == arg_index).then_some((arg_start, pos));
                }
                pos += 1;
            }
            b']' | b'}' => {
                depth = depth.saturating_sub(1);
                pos += 1;
            }
            b',' if depth == 1 => {
                if current_arg == arg_index {
                    return Some((arg_start, pos));
                }
                current_arg += 1;
                pos += 1;
                arg_start = pos;
            }
            _ => pos += 1,
        }
    }
    None
}

fn parse_rust_string(slice: &str, start: usize) -> Option<(String, usize)> {
    let bytes = slice.as_bytes();
    let mut pos = start + 1;
    let mut out = String::new();
    while pos < bytes.len() {
        let b = bytes[pos];
        if b == b'"' {
            return Some((out, pos + 1));
        }
        if b == b'\\' {
            pos += 1;
            let esc = *bytes.get(pos)?;
            pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'0' => out.push('\0'),
                b'\n' | b'\r' => {
                    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                        pos += 1;
                    }
                }
                b'x' => {
                    let hex = slice.get(pos..pos + 2)?;
                    let byte = u8::from_str_radix(hex, 16).ok()?;
                    out.push(char::from(byte));
                    pos += 2;
                }
                b'u' if bytes.get(pos) == Some(&b'{') => {
                    pos += 1;
                    let rel_end = slice[pos..].find('}')?;
                    let hex = &slice[pos..pos + rel_end];
                    let cp = u32::from_str_radix(hex, 16).ok()?;
                    out.push(char::from_u32(cp)?);
                    pos += rel_end + 1;
                }
                other => out.push(char::from(other)),
            }
            continue;
        }
        let ch = slice[pos..].chars().next()?;
        out.push(ch);
        pos += ch.len_utf8();
    }
    None
}

fn collect_string_literals_in_expr(slice: &str, base_offset: usize) -> Vec<(usize, String)> {
    let bytes = slice.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0_usize;
    while pos < bytes.len() {
        if bytes[pos..].starts_with(b"r\"") || bytes[pos..].starts_with(b"r#\"") {
            let hashes = usize::from(bytes[pos + 1] == b'#');
            let lit_start = pos;
            pos += 2 + hashes;
            let content_start = pos;
            while pos < bytes.len() {
                if bytes[pos] == b'"' && (hashes == 0 || bytes.get(pos + 1) == Some(&b'#')) {
                    out.push((
                        base_offset + lit_start,
                        slice[content_start..pos].to_owned(),
                    ));
                    pos += 1 + hashes;
                    break;
                }
                pos += 1;
            }
            continue;
        }
        if bytes[pos] == b'"'
            && let Some((s, next)) = parse_rust_string(slice, pos)
        {
            if !slice[..pos].trim_end().ends_with("env!(") {
                out.push((base_offset + pos, s));
            }
            pos = next;
            continue;
        }
        pos += 1;
    }
    out
}

fn is_allowed_ui_literal(lit: &str) -> bool {
    const BRAND_ALLOWLIST: &[&str] = &[
        "SHIV",
        "CompLock",
        "GameBanana",
        "gameinfo.gi",
        "deadlockconfig.com",
        "HoppCX",
        "jcStani",
        "Discord",
    ];
    const TECHNICAL_ACRONYMS: &[&str] = &["FOV"];
    if BRAND_ALLOWLIST.contains(&lit) {
        return true;
    }
    // Ignore `{var}` format placeholders when checking whether visible prose remains.
    let mut stripped = String::with_capacity(lit.len());
    let mut depth = 0_usize;
    for ch in lit.chars() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .all(|word| TECHNICAL_ACRONYMS.contains(&word))
}

fn hardcoded_ui_strings(rel: &str, raw: &str) -> Vec<String> {
    const TARGETS: &[(&str, usize, bool)] = &[
        ("Button::new(", 0, false),
        ("text(", 0, true),
        (".label(", 0, false),
        (".help(", 0, false),
        ("ui_kit::pill(", 0, false),
        ("ui_kit::banner(", 2, false),
        ("ui_kit::page_header(", 0, false),
        ("ui_kit::page_header(", 1, false),
        ("ui_kit::InputSpec::new(", 2, false),
        ("section_box(", 0, true),
        ("meta_pair(", 0, true),
    ];

    let stripped = strip_non_ui_sections(raw);
    let mut violations = Vec::new();
    for &(needle, arg_idx, boundary) in TARGETS {
        let mut search_from = 0_usize;
        while let Some(found) = stripped[search_from..].find(needle) {
            let start = search_from + found;
            search_from = start + needle.len();
            if boundary
                && start > 0
                && (stripped.as_bytes()[start - 1].is_ascii_alphanumeric()
                    || stripped.as_bytes()[start - 1] == b'.')
            {
                continue;
            }
            if stripped[..start].ends_with("fn ") {
                continue;
            }
            let open_paren = start + needle.len() - 1;
            let Some((arg_start, arg_end)) = call_arg_slice(&stripped, open_paren, arg_idx) else {
                continue;
            };
            for (lit_pos, lit) in
                collect_string_literals_in_expr(&stripped[arg_start..arg_end], arg_start)
            {
                if !is_allowed_ui_literal(&lit) {
                    let line = stripped[..lit_pos].bytes().filter(|&b| b == b'\n').count() + 1;
                    violations.push(format!("{rel}:{line}: hardcoded UI literal `{lit}`"));
                }
            }
        }
    }
    violations
}

#[test]
fn views_do_not_hardcode_english_ui_strings() {
    let mut violations = Vec::new();
    for rel in controller_files() {
        if matches!(
            rel.as_str(),
            "src/i18n.rs" | "src/icons.rs" | "src/probe.rs" | "src/samples.rs"
        ) {
            continue;
        }
        let raw = read_controller(&rel);
        violations.extend(hardcoded_ui_strings(&rel, &raw));
    }
    assert!(
        violations.is_empty(),
        "hardcoded UI string(s) found:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guards_catch_hardcoded_english_ui_strings() {
    let bad = r#"
        fn bad_view(n: usize) -> El {
            col()
                .child(Button::new("Click me"))
                .child(text(format!("Found {n} items")))
        }
    "#;
    let hits = hardcoded_ui_strings("src/sample_view.rs", bad);
    assert_eq!(hits.len(), 2, "{hits:?}");

    let lawful = r#"
        fn good_view(deg: u32) -> El {
            col()
                .child(Button::new(i18n::cancel()))
                .child(text("SHIV"))
                .child(text(format!("{deg}\u{00b0} FOV")))
        }
    "#;
    let ok_hits = hardcoded_ui_strings("src/sample_view.rs", lawful);
    assert!(ok_hits.is_empty(), "{ok_hits:?}");
}
