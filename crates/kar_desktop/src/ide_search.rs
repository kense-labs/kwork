//! Local project text search shared by the IDE search panel and its tests.

use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ignore::WalkBuilder;
use regex::{Regex, RegexBuilder};

use crate::studio_hub::MAX_EDITABLE_SOURCE_BYTES;

const MATCH_LIMIT: usize = 300;
const MAX_PATTERN_BYTES: usize = 4096;
const CONTEXT_BEFORE: usize = 8;
const CONTEXT_AFTER: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SearchOptions {
    pub(crate) match_case: bool,
    pub(crate) whole_word: bool,
    pub(crate) regex: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SearchError {
    Pattern(String),
    PatternTooLong,
    UnreadableWorkspace,
}

#[derive(Debug, Default)]
pub(crate) struct SearchResults {
    pub(crate) files: Vec<FileMatches>,
    pub(crate) count: usize,
    pub(crate) truncated: bool,
}

#[derive(Debug)]
pub(crate) struct FileMatches {
    pub(crate) path: PathBuf,
    pub(crate) matches: Vec<TextMatch>,
}

#[derive(Debug)]
pub(crate) struct TextMatch {
    pub(crate) line: usize,
    pub(crate) utf16_column: usize,
    pub(crate) snippet: String,
    pub(crate) highlight: Range<usize>,
}

pub(crate) fn search(
    workspace: &Path,
    query: &str,
    options: SearchOptions,
    overlays: &BTreeMap<PathBuf, Arc<str>>,
    cancelled: &AtomicBool,
) -> Result<SearchResults, SearchError> {
    let mut results = SearchResults::default();
    if query.is_empty() || cancelled.load(Ordering::Relaxed) {
        return Ok(results);
    }
    let pattern = compile_pattern(query, options)?;
    if !workspace.is_dir() {
        return Err(SearchError::UnreadableWorkspace);
    }
    let walker = WalkBuilder::new(workspace)
        .require_git(false)
        .parents(false)
        .follow_links(false)
        .sort_by_file_path(Path::cmp)
        .filter_entry(|entry| {
            entry.depth() == 0
                || !entry.file_type().is_some_and(|kind| kind.is_dir())
                || !matches!(
                    entry.file_name().to_str(),
                    Some(".git" | "node_modules" | "target")
                )
        })
        .build();
    for entry in walker {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.depth() == Some(0) => return Err(SearchError::UnreadableWorkspace),
            Err(_) => continue,
        };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(workspace) else {
            continue;
        };
        let text = match overlays.get(relative) {
            Some(overlay) => Arc::clone(overlay),
            None => {
                let Some(text) = read_text(entry.path()) else {
                    continue;
                };
                text.into()
            }
        };
        let mut matches = Vec::new();
        'lines: for (line, value) in text.split('\n').enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                break 'lines;
            }
            let value = value.strip_suffix('\r').unwrap_or(value);
            let mut previous_start = 0;
            let mut utf16_column = 0;
            for found in pattern.find_iter(value) {
                if results.count == MATCH_LIMIT {
                    results.truncated = true;
                    break 'lines;
                }
                utf16_column += value[previous_start..found.start()].encode_utf16().count();
                previous_start = found.start();
                let (snippet, highlight) = excerpt(value, found.range());
                matches.push(TextMatch {
                    line,
                    utf16_column,
                    snippet,
                    highlight,
                });
                results.count += 1;
            }
        }
        if !matches.is_empty() {
            results.files.push(FileMatches {
                path: relative.to_owned(),
                matches,
            });
        }
        if results.truncated {
            break;
        }
    }
    Ok(results)
}

fn compile_pattern(query: &str, options: SearchOptions) -> Result<Regex, SearchError> {
    if query.len() > MAX_PATTERN_BYTES {
        return Err(SearchError::PatternTooLong);
    }
    let literal;
    let mut pattern = if options.regex {
        query
    } else {
        literal = regex::escape(query);
        &literal
    };
    let whole_word;
    if options.whole_word {
        whole_word = format!(r"\b(?:{pattern})\b");
        pattern = &whole_word;
    }
    RegexBuilder::new(pattern)
        .case_insensitive(!options.match_case)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|error| SearchError::Pattern(error.to_string()))
}

pub(crate) fn read_text(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_EDITABLE_SOURCE_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_EDITABLE_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_EDITABLE_SOURCE_BYTES || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn excerpt(line: &str, matched: Range<usize>) -> (String, Range<usize>) {
    let start = line[..matched.start]
        .char_indices()
        .rev()
        .nth(CONTEXT_BEFORE - 1)
        .map_or(0, |(index, _)| index);
    let end = line[matched.start..]
        .char_indices()
        .nth(CONTEXT_AFTER)
        .map_or(line.len(), |(index, _)| matched.start + index);
    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    let highlight_start = snippet.len() + matched.start - start;
    let highlight_end = snippet.len() + matched.end.min(end) - start;
    snippet.push_str(&line[start..end]);
    if end < line.len() {
        snippet.push('…');
    }
    (snippet, highlight_start..highlight_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_prefers_unsaved_source_and_respects_ignores_and_utf16_columns() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let workspace = root.path();
        std::fs::write(workspace.join(".gitignore"), "ignored.k\n")?;
        std::fs::write(workspace.join("ignored.k"), "Module needle")?;
        std::fs::write(workspace.join("binary"), b"needle\x00")?;
        std::fs::write(workspace.join("main.k"), "old needle")?;
        std::fs::write(workspace.join("helper.k"), "let needle = 1;\r\n")?;
        let overlays = BTreeMap::from([(
            PathBuf::from("main.k"),
            Arc::<str>::from("未保存\n😀 Needle + NEEDLE + needlework\n"),
        )]);
        let options = SearchOptions {
            whole_word: true,
            ..SearchOptions::default()
        };
        let stop = AtomicBool::new(false);
        let results = search(workspace, "needle", options, &overlays, &stop).unwrap();
        assert_eq!(results.count, 3);
        assert_eq!(results.files[0].path, Path::new("helper.k"));
        let matches = &results.files[1].matches;
        assert_eq!(matches[0].line, 1);
        assert_eq!(matches[0].utf16_column, 3);
        assert_eq!(&matches[0].snippet[matches[0].highlight.clone()], "Needle");
        assert_eq!(&matches[1].snippet[matches[1].highlight.clone()], "NEEDLE");
        #[cfg(unix)]
        {
            let outside = tempfile::NamedTempFile::new()?;
            std::fs::write(outside.path(), "needle")?;
            std::os::unix::fs::symlink(outside.path(), workspace.join("link.k"))?;
            assert_eq!(
                search(workspace, "needle", options, &overlays, &stop)
                    .unwrap()
                    .count,
                3
            );
        }
        Ok(())
    }

    #[test]
    fn search_validates_patterns_honors_case_and_reports_its_limit() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::write(
            root.path().join("main.k"),
            format!("ITEM01\n{}", "item02\n".repeat(310)),
        )?;
        let overlays = BTreeMap::new();
        let stop = AtomicBool::new(false);
        let options = SearchOptions {
            match_case: true,
            regex: true,
            whole_word: false,
        };
        let matches = search(root.path(), r"item\d+", options, &overlays, &stop).unwrap();
        assert_eq!(matches.count, MATCH_LIMIT);
        assert!(matches.truncated);
        assert_eq!(matches.files[0].matches[0].line, 1);
        assert!(matches!(
            search(root.path(), "(", options, &overlays, &stop),
            Err(SearchError::Pattern(_))
        ));
        stop.store(true, Ordering::Relaxed);
        assert_eq!(
            search(root.path(), "item", options, &overlays, &stop)
                .unwrap()
                .count,
            0
        );
        Ok(())
    }
}
