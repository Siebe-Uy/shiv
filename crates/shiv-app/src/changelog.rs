//! Lightweight parser for Keep-a-Changelog files and GitHub release notes.

/// One release entry rendered in Settings → Updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangelogRelease {
    pub version: String,
    pub date: Option<String>,
    pub sections: Vec<ChangelogGroup>,
}

/// One subsection (`Features`, `Fixes`, etc.) within a [`ChangelogRelease`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangelogGroup {
    pub heading: String,
    pub items: Vec<ChangelogItem>,
}

/// Single bullet entry within a [`ChangelogGroup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangelogItem {
    pub scope: Option<String>,
    pub summary: String,
}

/// Parses a Keep-a-Changelog markdown document into non-empty release entries.
#[must_use]
pub fn parse_keep_a_changelog(markdown: &str) -> Vec<ChangelogRelease> {
    let mut releases = Vec::new();
    let mut current: Option<ChangelogRelease> = None;
    let mut group_idx: Option<usize> = None;

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix("## ") {
            if let Some(rel) = current.take().filter(release_has_items) {
                releases.push(rel);
            }
            group_idx = None;
            current = parse_release_heading(rest);
            continue;
        }
        let Some(rel) = current.as_mut() else {
            continue;
        };
        if let Some(heading) = trimmed.strip_prefix("### ") {
            let clean = strip_inline_markdown(heading.trim());
            rel.sections.push(ChangelogGroup {
                heading: clean,
                items: Vec::new(),
            });
            group_idx = Some(rel.sections.len() - 1);
            continue;
        }
        if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            && let Some(item) = parse_bullet_item(bullet)
        {
            push_item(rel, &mut group_idx, item);
        }
    }

    if let Some(rel) = current.filter(release_has_items) {
        releases.push(rel);
    }
    releases
}

/// Parses a single GitHub release notes body into a [`ChangelogRelease`].
#[must_use]
pub fn parse_release_notes(tag: &str, notes: &str) -> Option<ChangelogRelease> {
    let body = notes.trim();
    if body.is_empty() {
        return None;
    }
    let version = normalize_version(tag);
    if version.is_empty() {
        return None;
    }

    let mut rel = ChangelogRelease {
        version,
        date: None,
        sections: Vec::new(),
    };
    let mut group_idx: Option<usize> = None;

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(heading) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
        {
            let clean = strip_inline_markdown(heading.trim());
            if !clean.is_empty() {
                rel.sections.push(ChangelogGroup {
                    heading: clean,
                    items: Vec::new(),
                });
                group_idx = Some(rel.sections.len() - 1);
            }
            continue;
        }
        if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            if let Some(item) = parse_bullet_item(bullet) {
                push_item(&mut rel, &mut group_idx, item);
            }
            continue;
        }
        let summary = strip_inline_markdown(trimmed);
        if !summary.is_empty() {
            push_item(
                &mut rel,
                &mut group_idx,
                ChangelogItem {
                    scope: None,
                    summary,
                },
            );
        }
    }

    rel.sections.retain(|g| !g.items.is_empty());
    release_has_items(&rel).then_some(rel)
}

fn push_item(rel: &mut ChangelogRelease, group_idx: &mut Option<usize>, item: ChangelogItem) {
    let idx = if let Some(i) = *group_idx {
        i
    } else {
        rel.sections.push(ChangelogGroup {
            heading: String::new(),
            items: Vec::new(),
        });
        let i = rel.sections.len() - 1;
        *group_idx = Some(i);
        i
    };
    rel.sections[idx].items.push(item);
}

fn release_has_items(rel: &ChangelogRelease) -> bool {
    rel.sections.iter().any(|g| !g.items.is_empty())
}

fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed.strip_prefix('v').unwrap_or(trimmed).to_owned()
}

fn parse_release_heading(raw: &str) -> Option<ChangelogRelease> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (version_raw, rest) = if let Some(after_open) = trimmed.strip_prefix('[') {
        let end = after_open.find(']')?;
        let ver = &after_open[..end];
        let mut tail = after_open[end + 1..].trim();
        if let Some(after_paren) = tail.strip_prefix('(')
            && let Some(close_paren) = after_paren.find(')')
        {
            tail = after_paren[close_paren + 1..].trim();
        }
        (ver, tail)
    } else {
        let end = trimmed
            .find(|c: char| c.is_whitespace())
            .unwrap_or(trimmed.len());
        (&trimmed[..end], trimmed[end..].trim())
    };

    if version_raw.eq_ignore_ascii_case("unreleased") {
        return None;
    }

    let version = normalize_version(version_raw);
    if version.is_empty() {
        return None;
    }

    let date_part = rest.strip_prefix('-').unwrap_or(rest).trim();
    let date = (!date_part.is_empty()).then(|| date_part.to_owned());

    Some(ChangelogRelease {
        version,
        date,
        sections: Vec::new(),
    })
}

fn parse_bullet_item(raw: &str) -> Option<ChangelogItem> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (scope, rest) = extract_scope(trimmed);
    let summary = strip_inline_markdown(rest);
    if summary.is_empty() {
        return None;
    }

    Some(ChangelogItem { scope, summary })
}

fn extract_scope(text: &str) -> (Option<String>, &str) {
    if let Some(rest) = text.strip_prefix("*(")
        && let Some(end) = rest.find(")*")
    {
        let scope = rest[..end].trim();
        if !scope.is_empty() {
            return (Some(scope.to_owned()), rest[end + 2..].trim_start());
        }
    }
    if let Some(rest) = text.strip_prefix("**(")
        && let Some(end) = rest.find(")**")
    {
        let scope = rest[..end].trim();
        if !scope.is_empty() {
            return (Some(scope.to_owned()), rest[end + 3..].trim_start());
        }
    }
    if let Some(rest) = text.strip_prefix("**")
        && let Some(end) = rest.find(":**")
    {
        let scope = rest[..end].trim();
        if !scope.is_empty() {
            return (Some(scope.to_owned()), rest[end + 3..].trim_start());
        }
    }
    (None, text)
}

fn strip_inline_markdown(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '['
            && let Some(close_bracket) = find_char(&chars, i + 1, ']')
            && close_bracket + 1 < chars.len()
            && chars[close_bracket + 1] == '('
            && let Some(close_paren) = find_char(&chars, close_bracket + 2, ')')
        {
            for &ch in &chars[i + 1..close_bracket] {
                if ch != '`' && ch != '*' {
                    out.push(ch);
                }
            }
            i = close_paren + 1;
            continue;
        }
        let ch = chars[i];
        if ch != '`' && ch != '*' {
            out.push(ch);
        }
        i += 1;
    }

    out.trim().to_owned()
}

fn find_char(chars: &[char], start: usize, needle: char) -> Option<usize> {
    chars[start..]
        .iter()
        .position(|&c| c == needle)
        .map(|rel| start + rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keep_a_changelog_releases_and_scopes() {
        let md = r"# Changelog

## [Unreleased]
## [0.25.0](https://github.com/baxter-society/shiv/compare/v0.24.1...v0.25.0) - 2026-12-11

### Features
- *(ui,core,api)* add `Settings` kit, [guide](https://example.com), and audit

### Fixes
- *(ui)* avoid unused imports on non-Linux targets

## [0.24.1] - 2026-12-10

### Fixes
- **launcher:** handle spaces in path
";

        let parsed = parse_keep_a_changelog(md);
        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].version, "0.25.0");
        assert_eq!(parsed[0].date.as_deref(), Some("2026-12-11"));
        assert_eq!(parsed[0].sections.len(), 2);
        assert_eq!(parsed[0].sections[0].heading, "Features");
        assert_eq!(
            parsed[0].sections[0].items[0],
            ChangelogItem {
                scope: Some("ui,core,api".into()),
                summary: "add Settings kit, guide, and audit".into(),
            }
        );
        assert_eq!(parsed[0].sections[1].heading, "Fixes");
        assert_eq!(
            parsed[0].sections[1].items[0],
            ChangelogItem {
                scope: Some("ui".into()),
                summary: "avoid unused imports on non-Linux targets".into(),
            }
        );

        assert_eq!(parsed[1].version, "0.24.1");
        assert_eq!(parsed[1].date.as_deref(), Some("2026-12-10"));
        assert_eq!(
            parsed[1].sections[0].items[0],
            ChangelogItem {
                scope: Some("launcher".into()),
                summary: "handle spaces in path".into(),
            }
        );
    }

    #[test]
    fn parses_release_notes_and_handles_empty_input() {
        assert_eq!(parse_release_notes("v0.26.0", "   \n  "), None);

        let rel = parse_release_notes(
            "v0.26.0",
            "### Features\n- *(browse)* add **scroll** restoration\n\nHotfix for crash",
        )
        .unwrap();
        assert_eq!(rel.version, "0.26.0");
        assert_eq!(rel.date, None);
        assert_eq!(rel.sections.len(), 1);
        assert_eq!(rel.sections[0].heading, "Features");
        assert_eq!(rel.sections[0].items.len(), 2);
        assert_eq!(rel.sections[0].items[0].scope.as_deref(), Some("browse"));
        assert_eq!(rel.sections[0].items[0].summary, "add scroll restoration");
        assert_eq!(rel.sections[0].items[1].scope, None);
        assert_eq!(rel.sections[0].items[1].summary, "Hotfix for crash");
    }
}
