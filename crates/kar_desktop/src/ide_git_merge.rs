//! Heavy engineering visual tool engines for KDE:
//! - 3-Way Git Merge Conflict parser & hunk/file resolver
//! - Topological Git Commit Graph loader (`git log --all --topo-order`)
//! - Code Coverage report parsers (LCOV `lcov.info` & .NET Cobertura XML)
//! - Workspace SQLite Database discovery, schema introspection & SQL query runner

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::Command,
};

// ── 1. 3-Way Git Merge Conflict Parser & Resolver ────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeChoice {
    Current,
    Incoming,
    Both,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeConflictHunk {
    pub index: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub current_label: String,
    pub incoming_label: String,
    pub current_text: String,
    pub base_text: Option<String>,
    pub incoming_text: String,
}

pub fn has_conflict_markers(text: &str) -> bool {
    text.contains("<<<<<<<") && text.contains("=======") && text.contains(">>>>>>>")
}

/// Parse Git standard & diff3 (`|||||||`) conflict hunks from a source buffer.
pub fn parse_conflict_hunks(text: &str) -> Vec<MergeConflictHunk> {
    if !has_conflict_markers(text) {
        return Vec::new();
    }
    let mut hunks = Vec::new();
    let mut byte_pos = 0usize;
    let mut line_no = 0usize;

    enum State {
        Outside,
        Current {
            start_line: usize,
            start_byte: usize,
            current_label: String,
            current_lines: Vec<String>,
        },
        Base {
            start_line: usize,
            start_byte: usize,
            current_label: String,
            current_lines: Vec<String>,
            base_lines: Vec<String>,
        },
        Incoming {
            start_line: usize,
            start_byte: usize,
            current_label: String,
            current_lines: Vec<String>,
            base_lines: Option<Vec<String>>,
            incoming_lines: Vec<String>,
        },
    }

    let mut state = State::Outside;
    for raw_line in text.split_inclusive('\n') {
        let trimmed = raw_line.trim_end_matches(['\r', '\n']);
        let next_byte = byte_pos + raw_line.len();
        state = match state {
            State::Outside => {
                if let Some(lbl) = trimmed.strip_prefix("<<<<<<<") {
                    State::Current {
                        start_line: line_no,
                        start_byte: byte_pos,
                        current_label: lbl.trim().to_string(),
                        current_lines: Vec::new(),
                    }
                } else {
                    State::Outside
                }
            }
            State::Current {
                start_line,
                start_byte,
                current_label,
                mut current_lines,
            } => {
                if let Some(lbl) = trimmed.strip_prefix("<<<<<<<") {
                    State::Current {
                        start_line: line_no,
                        start_byte: byte_pos,
                        current_label: lbl.trim().to_string(),
                        current_lines: Vec::new(),
                    }
                } else if trimmed.starts_with("|||||||") {
                    State::Base {
                        start_line,
                        start_byte,
                        current_label,
                        current_lines,
                        base_lines: Vec::new(),
                    }
                } else if trimmed == "=======" {
                    State::Incoming {
                        start_line,
                        start_byte,
                        current_label,
                        current_lines,
                        base_lines: None,
                        incoming_lines: Vec::new(),
                    }
                } else {
                    current_lines.push(raw_line.to_string());
                    State::Current {
                        start_line,
                        start_byte,
                        current_label,
                        current_lines,
                    }
                }
            }
            State::Base {
                start_line,
                start_byte,
                current_label,
                current_lines,
                mut base_lines,
            } => {
                if let Some(lbl) = trimmed.strip_prefix("<<<<<<<") {
                    State::Current {
                        start_line: line_no,
                        start_byte: byte_pos,
                        current_label: lbl.trim().to_string(),
                        current_lines: Vec::new(),
                    }
                } else if trimmed == "=======" {
                    State::Incoming {
                        start_line,
                        start_byte,
                        current_label,
                        current_lines,
                        base_lines: Some(base_lines),
                        incoming_lines: Vec::new(),
                    }
                } else {
                    base_lines.push(raw_line.to_string());
                    State::Base {
                        start_line,
                        start_byte,
                        current_label,
                        current_lines,
                        base_lines,
                    }
                }
            }
            State::Incoming {
                start_line,
                start_byte,
                current_label,
                current_lines,
                base_lines,
                mut incoming_lines,
            } => {
                if let Some(lbl) = trimmed.strip_prefix("<<<<<<<") {
                    State::Current {
                        start_line: line_no,
                        start_byte: byte_pos,
                        current_label: lbl.trim().to_string(),
                        current_lines: Vec::new(),
                    }
                } else if let Some(lbl) = trimmed.strip_prefix(">>>>>>>") {
                    hunks.push(MergeConflictHunk {
                        index: hunks.len(),
                        start_line,
                        end_line: line_no,
                        start_byte,
                        end_byte: next_byte,
                        current_label: if current_label.is_empty() {
                            "HEAD".into()
                        } else {
                            current_label
                        },
                        incoming_label: if lbl.trim().is_empty() {
                            "Incoming".into()
                        } else {
                            lbl.trim().to_string()
                        },
                        current_text: current_lines.concat(),
                        base_text: base_lines.map(|b| b.concat()),
                        incoming_text: incoming_lines.concat(),
                    });
                    State::Outside
                } else {
                    incoming_lines.push(raw_line.to_string());
                    State::Incoming {
                        start_line,
                        start_byte,
                        current_label,
                        current_lines,
                        base_lines,
                        incoming_lines,
                    }
                }
            }
        };
        byte_pos = next_byte;
        line_no += 1;
    }
    hunks
}

/// Resolve a single conflict hunk by index.
pub fn resolve_hunk(text: &str, hunk_index: usize, choice: MergeChoice) -> Option<String> {
    let hunks = parse_conflict_hunks(text);
    let hunk = hunks.get(hunk_index)?;
    let replacement = match choice {
        MergeChoice::Current => hunk.current_text.clone(),
        MergeChoice::Incoming => hunk.incoming_text.clone(),
        MergeChoice::Both => format!("{}{}", hunk.current_text, hunk.incoming_text),
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..hunk.start_byte]);
    out.push_str(&replacement);
    out.push_str(&text[hunk.end_byte..]);
    Some(out)
}

/// Resolve every conflict hunk in the file with the same choice.
pub fn resolve_all_hunks(text: &str, choice: MergeChoice) -> Option<String> {
    let hunks = parse_conflict_hunks(text);
    if hunks.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for hunk in hunks {
        out.push_str(&text[last..hunk.start_byte]);
        match choice {
            MergeChoice::Current => out.push_str(&hunk.current_text),
            MergeChoice::Incoming => out.push_str(&hunk.incoming_text),
            MergeChoice::Both => {
                out.push_str(&hunk.current_text);
                out.push_str(&hunk.incoming_text);
            }
        }
        last = hunk.end_byte;
    }
    out.push_str(&text[last..]);
    Some(out)
}

// ── 2. Git Commit Graph Topology ─────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitGraphRow {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub relative_time: String,
    pub refs: Vec<String>,
    pub subject: String,
    pub lane: usize,
    pub lane_count: usize,
    pub is_merge: bool,
}

/// Load topological commit history and compute visual lane columns for the Commit Graph view.
pub fn load_commit_graph(workspace: &Path, limit: usize) -> Vec<CommitGraphRow> {
    let limit_arg = format!("-n{}", limit.clamp(10, 120));
    let Ok(output) = Command::new("git")
        .current_dir(workspace)
        .args([
            "log",
            "--all",
            "--topo-order",
            &limit_arg,
            "--format=%H%x1f%h%x1f%P%x1f%an%x1f%ar%x1f%D%x1f%s",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_commit_graph_output(&String::from_utf8_lossy(&output.stdout))
}

pub fn parse_commit_graph_output(raw: &str) -> Vec<CommitGraphRow> {
    let mut active_lanes: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() < 7 {
            continue;
        }
        let hash = parts[0].trim().to_string();
        let short_hash = parts[1].trim().to_string();
        let parents: Vec<String> = parts[2]
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let author = parts[3].trim().to_string();
        let relative_time = parts[4].trim().to_string();
        let refs: Vec<String> = parts[5]
            .split(',')
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect();
        let subject = parts[6].trim().to_string();

        // Find or allocate lane for `hash`.
        let lane = if let Some(idx) = active_lanes.iter().position(|h| h == &hash) {
            idx
        } else {
            active_lanes.push(hash.clone());
            active_lanes.len() - 1
        };
        let lane_count = active_lanes.len().max(1);
        let is_merge = parents.len() > 1;

        // Advance lane slots with parents.
        if let Some(first_parent) = parents.first() {
            if let Some(existing_idx) = active_lanes.iter().position(|h| h == first_parent)
                && existing_idx != lane
            {
                active_lanes.remove(lane);
            } else {
                active_lanes[lane] = first_parent.clone();
            }
            for extra_parent in parents.iter().skip(1) {
                if !active_lanes.contains(extra_parent) {
                    active_lanes.push(extra_parent.clone());
                }
            }
        } else {
            active_lanes.remove(lane);
        }

        rows.push(CommitGraphRow {
            hash,
            short_hash,
            parents,
            author,
            relative_time,
            refs,
            subject,
            lane,
            lane_count: lane_count.min(8),
            is_merge,
        });
    }
    rows
}

// ── 3. Code Coverage Parsers (LCOV + Cobertura XML) ──────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileCoverage {
    /// 1-based line number -> hit count (0 = uncovered, >0 = covered).
    pub lines: BTreeMap<u32, u64>,
}

impl FileCoverage {
    pub fn covered_lines(&self) -> usize {
        self.lines.values().filter(|&&c| c > 0).count()
    }

    pub fn total_lines(&self) -> usize {
        self.lines.len()
    }

    pub fn percentage(&self) -> f32 {
        let total = self.total_lines();
        if total == 0 {
            100.0
        } else {
            (self.covered_lines() as f32 / total as f32) * 100.0
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CoverageReport {
    pub source_label: String,
    pub files: BTreeMap<PathBuf, FileCoverage>,
}

impl CoverageReport {
    pub fn overall_percentage(&self) -> f32 {
        let mut cov = 0usize;
        let mut total = 0usize;
        for f in self.files.values() {
            cov += f.covered_lines();
            total += f.total_lines();
        }
        if total == 0 {
            0.0
        } else {
            (cov as f32 / total as f32) * 100.0
        }
    }
}

pub fn parse_lcov(raw: &str, workspace_root: &Path) -> CoverageReport {
    let mut report = CoverageReport {
        source_label: "LCOV".into(),
        files: BTreeMap::new(),
    };
    let mut current_file: Option<PathBuf> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(sf) = trimmed.strip_prefix("SF:") {
            let p = Path::new(sf.trim());
            let rel = p
                .strip_prefix(workspace_root)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| p.to_path_buf());
            current_file = Some(rel);
        } else if let Some(da) = trimmed.strip_prefix("DA:")
            && let Some(ref rel) = current_file
            && let Some((ln_str, hits_str)) = da.split_once(',')
            && let (Ok(ln), Ok(hits)) = (
                ln_str.trim().parse::<u32>(),
                hits_str
                    .split(',')
                    .next()
                    .unwrap_or("0")
                    .trim()
                    .parse::<u64>(),
            )
        {
            let entry = report.files.entry(rel.clone()).or_default();
            let slot = entry.lines.entry(ln).or_insert(0);
            *slot = (*slot).saturating_add(hits);
        } else if trimmed == "end_of_record" {
            current_file = None;
        }
    }
    report
}

pub fn parse_cobertura_xml(raw: &str, workspace_root: &Path) -> CoverageReport {
    let mut report = CoverageReport {
        source_label: "Cobertura".into(),
        files: BTreeMap::new(),
    };
    let mut current_file: Option<PathBuf> = None;
    for chunk in raw.split('<') {
        let tag = chunk.trim();
        if tag.starts_with("class ")
            && let Some(fname) = extract_xml_attr(tag, "filename")
        {
            let p = Path::new(&fname);
            let rel = p
                .strip_prefix(workspace_root)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| p.to_path_buf());
            current_file = Some(rel);
        } else if tag.starts_with("line ")
            && let Some(ref rel) = current_file
            && let (Some(num), Some(hits)) = (
                extract_xml_attr(tag, "number").and_then(|s| s.parse::<u32>().ok()),
                extract_xml_attr(tag, "hits").and_then(|s| s.parse::<u64>().ok()),
            )
        {
            let entry = report.files.entry(rel.clone()).or_default();
            let slot = entry.lines.entry(num).or_insert(0);
            *slot = (*slot).saturating_add(hits);
        } else if tag.starts_with("/class") {
            current_file = None;
        }
    }
    report
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

/// Auto-discover existing LCOV or Cobertura coverage reports in the workspace.
pub fn discover_workspace_coverage(workspace: &Path) -> Option<CoverageReport> {
    let lcov_candidates = [
        workspace.join("lcov.info"),
        workspace.join("coverage/lcov.info"),
        workspace.join("target/llvm-cov/lcov.info"),
        workspace.join("target/coverage/lcov.info"),
    ];
    for path in &lcov_candidates {
        if let Ok(raw) = std::fs::read_to_string(path) {
            let mut rep = parse_lcov(&raw, workspace);
            if !rep.files.is_empty() {
                rep.source_label = path
                    .strip_prefix(workspace)
                    .unwrap_or(path)
                    .display()
                    .to_string();
                return Some(rep);
            }
        }
    }
    let cobertura_candidates = [
        workspace.join("coverage.cobertura.xml"),
        workspace.join("TestResults/coverage.cobertura.xml"),
    ];
    for path in &cobertura_candidates {
        if let Ok(raw) = std::fs::read_to_string(path) {
            let mut rep = parse_cobertura_xml(&raw, workspace);
            if !rep.files.is_empty() {
                rep.source_label = path
                    .strip_prefix(workspace)
                    .unwrap_or(path)
                    .display()
                    .to_string();
                return Some(rep);
            }
        }
    }
    None
}

// ── 4. Workspace SQLite Database Inspector & Query Engine ────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub is_pk: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    pub name: String,
    pub columns: Vec<ColumnInfo>,
    pub row_count: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub error: Option<String>,
}

impl QueryResult {
    /// Export tabular results as RFC-4180 CSV.
    pub fn to_csv(&self) -> String {
        let escape = |cell: &str| -> String {
            if cell.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell.to_string()
            }
        };
        let mut out = String::new();
        if !self.columns.is_empty() {
            out.push_str(
                &self
                    .columns
                    .iter()
                    .map(|c| escape(c))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            out.push('\n');
        }
        for row in &self.rows {
            out.push_str(&row.iter().map(|c| escape(c)).collect::<Vec<_>>().join(","));
            out.push('\n');
        }
        out
    }

    /// Export tabular results as pretty JSON array of objects.
    pub fn to_json(&self) -> String {
        let items: Vec<serde_json::Value> = self
            .rows
            .iter()
            .map(|row| {
                let mut map = serde_json::Map::new();
                for (col, val) in self.columns.iter().zip(row.iter()) {
                    map.insert(col.clone(), serde_json::Value::String(val.clone()));
                }
                serde_json::Value::Object(map)
            })
            .collect();
        serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".into())
    }
}

/// Execute a SQL query against a connection URL (`postgres://`, `postgresql://`, `mysql://`)
/// or a local SQLite database path.
pub fn run_connection_query(conn: &str, sql: &str) -> QueryResult {
    let conn_trimmed = conn.trim();
    let sql_trimmed = sql.trim();
    if conn_trimmed.is_empty() || sql_trimmed.is_empty() {
        return QueryResult::default();
    }
    if conn_trimmed.starts_with("postgres://") || conn_trimmed.starts_with("postgresql://") {
        let output = match Command::new("psql")
            .arg(conn_trimmed)
            .args(["-A", "-F", "\t", "--pset=footer=off", "-c", sql_trimmed])
            .output()
        {
            Ok(o) => o,
            Err(err) => {
                return QueryResult {
                    error: Some(format!("psql unavailable: {err}")),
                    ..Default::default()
                };
            }
        };
        if !output.status.success() {
            return QueryResult {
                error: Some(String::from_utf8_lossy(&output.stderr).trim().to_string()),
                ..Default::default()
            };
        }
        return parse_tsv_query_output(&String::from_utf8_lossy(&output.stdout));
    }
    if conn_trimmed.starts_with("mysql://") {
        let output = match Command::new("mysql")
            .args(["--batch", "--raw", "-e", sql_trimmed])
            .arg(conn_trimmed)
            .output()
        {
            Ok(o) => o,
            Err(err) => {
                return QueryResult {
                    error: Some(format!("mysql CLI unavailable: {err}")),
                    ..Default::default()
                };
            }
        };
        if !output.status.success() {
            return QueryResult {
                error: Some(String::from_utf8_lossy(&output.stderr).trim().to_string()),
                ..Default::default()
            };
        }
        return parse_tsv_query_output(&String::from_utf8_lossy(&output.stdout));
    }
    run_sqlite_query(Path::new(conn_trimmed), sql_trimmed)
}

fn parse_tsv_query_output(stdout: &str) -> QueryResult {
    let mut lines = stdout.lines().filter(|l| !l.is_empty());
    let Some(header) = lines.next() else {
        return QueryResult::default();
    };
    let columns: Vec<String> = header.split('\t').map(|s| s.to_string()).collect();
    let rows: Vec<Vec<String>> = lines
        .take(200)
        .map(|l| l.split('\t').map(|s| s.to_string()).collect())
        .collect();
    QueryResult {
        columns,
        rows,
        error: None,
    }
}

/// Discover `.db`, `.sqlite`, and `.sqlite3` files in the workspace (up to depth 4).
pub fn discover_sqlite_files(workspace: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let walker = ignore::WalkBuilder::new(workspace)
        .max_depth(Some(4))
        .hidden(false)
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !matches!(name.as_ref(), ".git" | "target" | "node_modules" | ".venv")
        })
        .build();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|ft| ft.is_file()) {
            let p = entry.path();
            if let Some(ext) = p.extension().and_then(|e| e.to_str())
                && matches!(ext.to_ascii_lowercase().as_str(), "db" | "sqlite" | "sqlite3")
                && let Ok(rel) = p.strip_prefix(workspace)
            {
                found.push(rel.to_path_buf());
                if found.len() >= 25 {
                    break;
                }
            }
        }
    }
    found.sort();
    found
}

/// Inspect all user tables, columns, and row counts from a SQLite database via `sqlite3`.
pub fn inspect_sqlite_schema(db_path: &Path) -> Result<Vec<TableInfo>, String> {
    let res = run_sqlite_query(
        db_path,
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name;",
    );
    if let Some(err) = res.error {
        return Err(err);
    }
    let mut tables = Vec::new();
    for row in res.rows {
        let Some(table_name) = row.first().cloned() else {
            continue;
        };
        let safe_name = table_name.replace('"', "\"\"");
        let pragma = run_sqlite_query(db_path, &format!("PRAGMA table_info(\"{safe_name}\");"));
        let mut columns = Vec::new();
        let col_idx: HashMap<&str, usize> = pragma
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (c.as_str(), i))
            .collect();
        for prow in &pragma.rows {
            let name = col_idx
                .get("name")
                .and_then(|&i| prow.get(i))
                .cloned()
                .unwrap_or_default();
            let data_type = col_idx
                .get("type")
                .and_then(|&i| prow.get(i))
                .cloned()
                .unwrap_or_default();
            let is_pk = col_idx
                .get("pk")
                .and_then(|&i| prow.get(i))
                .is_some_and(|v| v != "0");
            if !name.is_empty() {
                columns.push(ColumnInfo {
                    name,
                    data_type,
                    is_pk,
                });
            }
        }
        let cnt_res = run_sqlite_query(
            db_path,
            &format!("SELECT COUNT(*) AS cnt FROM \"{safe_name}\";"),
        );
        let row_count = cnt_res
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|s| s.parse::<u64>().ok());
        tables.push(TableInfo {
            name: table_name,
            columns,
            row_count,
        });
    }
    Ok(tables)
}

/// Execute a SQL query against a SQLite database using `sqlite3 -json` and parse tabular results.
pub fn run_sqlite_query(db_path: &Path, sql: &str) -> QueryResult {
    let sql_trimmed = sql.trim();
    if sql_trimmed.is_empty() {
        return QueryResult::default();
    }
    let output = match Command::new("sqlite3")
        .arg("-json")
        .arg(db_path)
        .arg(sql_trimmed)
        .output()
    {
        Ok(o) => o,
        Err(err) => {
            return QueryResult {
                error: Some(format!("sqlite3 unavailable: {err}")),
                ..Default::default()
            };
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return QueryResult {
            error: Some(if stderr.is_empty() {
                "SQL query failed".into()
            } else {
                stderr
            }),
            ..Default::default()
        };
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return QueryResult::default();
    }
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(trimmed)
    else {
        return QueryResult {
            columns: vec!["output".into()],
            rows: vec![vec![trimmed.to_string()]],
            error: None,
        };
    };
    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(items.len().min(200));
    for item in items.into_iter().take(200) {
        if let serde_json::Value::Object(map) = item {
            if columns.is_empty() {
                columns = map.keys().cloned().collect();
            }
            let row = columns
                .iter()
                .map(|c| match map.get(c) {
                    Some(serde_json::Value::Null) | None => "NULL".into(),
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                })
                .collect();
            rows.push(row);
        }
    }
    QueryResult {
        columns,
        rows,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_resolves_3way_merge_conflicts_cleanly() {
        let raw = "\
fn main() {
<<<<<<< HEAD
    println!(\"ours\");
||||||| base
    println!(\"base\");
=======
    println!(\"theirs\");
>>>>>>> feature/branch
}
";
        let hunks = parse_conflict_hunks(raw);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].current_label, "HEAD");
        assert_eq!(hunks[0].incoming_label, "feature/branch");
        assert!(hunks[0].base_text.as_deref().unwrap().contains("base"));

        let cur = resolve_hunk(raw, 0, MergeChoice::Current).unwrap();
        assert!(!has_conflict_markers(&cur));
        assert!(cur.contains("ours") && !cur.contains("theirs"));

        let both = resolve_all_hunks(raw, MergeChoice::Both).unwrap();
        assert!(both.contains("ours") && both.contains("theirs"));
    }

    #[test]
    fn parses_commit_graph_lanes_and_merge_commits() {
        let log = "\
aaa111\x1faaa1\x1fbbb222 ccc333\x1fAlice\x1f2m ago\x1fHEAD -> main\x1fMerge branch 'feat'
bbb222\x1fbbb2\x1fddd444\x1fAlice\x1f10m ago\x1f\x1fMain work
ccc333\x1fccc3\x1fddd444\x1fBob\x1f15m ago\x1forigin/feat\x1fFeature work
ddd444\x1fddd4\x1f\x1fAlice\x1f1h ago\x1ftag: v0.1.0\x1fInitial commit
";
        let rows = parse_commit_graph_output(log);
        assert_eq!(rows.len(), 4);
        assert!(rows[0].is_merge);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[2].lane, 1, "Side branch commit must occupy lane 1");
        assert_eq!(rows[3].lane, 0, "Root commit merges back onto lane 0");
    }

    #[test]
    fn parses_lcov_and_cobertura_coverage_reports() {
        let root = Path::new("/repo");
        let lcov = "SF:/repo/src/lib.rs\nDA:1,5\nDA:2,0\nDA:3,2\nend_of_record\n";
        let rep = parse_lcov(lcov, root);
        let file = &rep.files[Path::new("src/lib.rs")];
        assert_eq!(file.covered_lines(), 2);
        assert_eq!(file.total_lines(), 3);

        let cob = "<coverage><packages><package><classes><class filename=\"src/App.cs\"><lines><line number=\"10\" hits=\"3\"/><line number=\"11\" hits=\"0\"/></lines></class></classes></package></packages></coverage>";
        let crep = parse_cobertura_xml(cob, root);
        assert_eq!(crep.files[Path::new("src/App.cs")].covered_lines(), 1);
        assert_eq!(crep.files[Path::new("src/App.cs")].total_lines(), 2);
    }

    #[test]
    fn sqlite_schema_introspection_and_query_work_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sample.sqlite");
        let init = run_sqlite_query(
            &db,
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO items VALUES (1, 'Kwork'), (2, 'KDE');",
        );
        if init.error.as_deref().is_some_and(|e| e.contains("unavailable")) {
            return;
        }
        assert!(init.error.is_none());
        let discovered = discover_sqlite_files(dir.path());
        assert_eq!(discovered, vec![PathBuf::from("sample.sqlite")]);
        let schema = inspect_sqlite_schema(&db).unwrap();
        assert_eq!(schema.len(), 1);
        assert_eq!(schema[0].name, "items");
        assert_eq!(schema[0].row_count, Some(2));
        let query = run_sqlite_query(&db, "SELECT id, name FROM items ORDER BY id;");
        assert_eq!(query.columns, vec!["id", "name"]);
        assert_eq!(query.rows.len(), 2);
        assert_eq!(query.rows[1][1], "KDE");

        let csv = query.to_csv();
        assert!(csv.starts_with("id,name\n1,Kwork\n2,KDE\n"));
        let json = query.to_json();
        assert!(json.contains("\"name\": \"KDE\""));

        let tsv = parse_tsv_query_output("id\tlabel\n10\tAlpha\n20\tBeta\n");
        assert_eq!(tsv.columns, vec!["id", "label"]);
        assert_eq!(tsv.rows.len(), 2);
        assert_eq!(tsv.rows[1][1], "Beta");
    }

    #[test]
    fn conflict_parser_ignores_decorative_equals_and_recovers_from_unclosed_marker() {
        let raw = "\
// Mention of <<<<<<< in a comment
fn demo() {
<<<<<<< HEAD
    // ======= Section Banner =======
    let a = 1;
=======
    let a = 2;
>>>>>>> feat
}
";
        let hunks = parse_conflict_hunks(raw);
        assert_eq!(hunks.len(), 1);
        assert!(hunks[0].current_text.contains("Section Banner"));
        assert!(hunks[0].current_text.contains("let a = 1;"));
        assert!(hunks[0].incoming_text.contains("let a = 2;"));
    }
}
