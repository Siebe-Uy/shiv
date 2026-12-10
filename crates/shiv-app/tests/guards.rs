//! Event-loop and worker guards for `shiv-app`, mirroring `shiv-ui/tests/guards.rs`.
//!
//! Ensures UI-agnostic app helpers never block outside `spawn_worker` or
//! declared `/// Worker body` functions, never touch `thread_local!` inside
//! worker closures, and park on `Condvar` instead of polling locked state.

use std::collections::BTreeSet;
use std::fmt;

const FILE_RULE: &str = "a file read or write on the event loop; move it into a \
                         spawn_worker closure or mark as Worker body";
const DIALOG_RULE: &str = "a file dialog on the event loop; construct and show it \
                           in a spawn_worker closure";
const NETWORK_RULE: &str = "network on the event loop; the request belongs in a \
                            spawn_worker closure (ureq::Agent construction alone is fine)";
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
const LIB_FILE: &str = "src/lib.rs";

const MODULES_UNDER_GUARD: &[&str] = &[
    "builder_bridge",
    "catalog_cache",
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
];

const MODULES_OUTSIDE_THE_GUARDS: &[(&str, &str)] = &[
    (
        "cli",
        "pure argument parsing; main prints its answer before the event loop exists",
    ),
    (
        "describe",
        "pure view-model text; it performs no I/O of any kind",
    ),
    (
        "format",
        "pure number and byte-size formatting; it performs no I/O of any kind",
    ),
    (
        "link_target",
        "pure pasted-link classification; it performs no I/O of any kind",
    ),
    (
        "log",
        "the cfg(windows) diagnostics appender: a Mutex-guarded bounded \
         write, a deliberate exception",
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
            "link" if colons => {
                let rest = &self.source[end + 2..];
                if rest.starts_with("open_web_link(") || rest.starts_with("open_folder(") {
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
            "spawn_worker" | "spawn_save" | "spawn_open_link" if call => {
                self.pending_spawn = true;
            }
            "upgrade_in_event_loop" | "invoke_from_event_loop" if call => {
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
        // Bare `fs::File` type references do no I/O; `File::open`/`create`/`options` are caught by the `File` arm.
        let bare_file_type = call.starts_with("File")
            && !call
                .as_bytes()
                .get(4)
                .is_some_and(|&b| is_word_byte(b) || b == b':');
        if !stat_class && !bare_file_type {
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
        let worker_body = self.doc.as_ref().is_some_and(|block| block.worker_body);
        self.doc = None;
        self.pending_fn_depth = Some(self.stack.len());
        self.pending_fn_is_worker_body = worker_body;
        if let Some((name_start, name_end)) = self.word_after_whitespace(end) {
            self.ignore_fn_decl_name_at = Some(name_start);
            if worker_body {
                self.scan
                    .worker_body_fns
                    .insert(self.source[name_start..name_end].to_owned());
            }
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

fn read_source(path: &str) -> String {
    let full = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("could not read {path}: {e}"))
}

fn collect_rs_files(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let rel = format!("{prefix}/{name}");
        if path.is_dir() {
            collect_rs_files(&path, &rel, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(rel);
        }
    }
}

fn guarded_files() -> Vec<String> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for module in MODULES_UNDER_GUARD {
        let single = format!("src/{module}.rs");
        if manifest_dir.join(&single).is_file() {
            out.push(single);
        } else {
            let dir_rel = format!("src/{module}");
            collect_rs_files(&manifest_dir.join(&dir_rel), &dir_rel, &mut out);
        }
    }
    out
}

#[test]
fn every_module_lib_declares_is_under_the_guards() {
    let lib_source = read_source(LIB_FILE);
    let lib_scan = scan(&lib_source);
    let declared: BTreeSet<&str> = lib_scan.modules.iter().map(String::as_str).collect();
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
        "lib.rs declares modules the guards do not read: {unexplained:?}; \
         add them to MODULES_UNDER_GUARD, or to MODULES_OUTSIDE_THE_GUARDS with a reason"
    );
    let unknown: Vec<_> = under_guard.difference(&declared).cloned().collect();
    assert!(
        unknown.is_empty(),
        "the guards read modules lib.rs does not declare: {unknown:?}"
    );
    let stale: Vec<_> = outside.difference(&declared).cloned().collect();
    assert!(
        stale.is_empty(),
        "recorded exceptions that lib.rs no longer declares: {stale:?}"
    );
}

#[test]
fn planted_offenses_in_real_shiv_app_sources_are_caught() {
    const CANARY: &str = "\nfn shiv_guard_canary(queue: &Mutex<Vec<String>>) {\n    \
                          let _ = std::fs::read_to_string(\"x\");\n    loop {\n        \
                          if queue.lock().unwrap().pop().is_none() {\n            \
                          std::thread::sleep(Duration::from_millis(5));\n        }\n    }\n}\n";
    for file in ["src/runtime.rs", "src/thumbs.rs"] {
        let source = format!("{}{}", read_source(file), CANARY);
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
fn shiv_app_blocks_nothing_outside_workers() {
    let mut blockers = Vec::new();
    for file in guarded_files() {
        let source = read_source(&file);
        for finding in event_loop_blockers(&source) {
            blockers.push(format!("{file}: {finding}"));
        }
    }
    assert!(
        blockers.is_empty(),
        "blocking calls outside workers:\n{}",
        blockers.join("\n")
    );
}

#[test]
fn shiv_app_workers_never_poll_locked_state() {
    let mut polls = Vec::new();
    for file in guarded_files() {
        let source = read_source(&file);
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
fn shiv_app_workers_never_access_thread_locals() {
    let mut violations = Vec::new();
    for file in guarded_files() {
        let source = read_source(&file);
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
