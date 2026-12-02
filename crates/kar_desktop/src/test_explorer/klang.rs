//! K's CLI exposes JSON discovery and structured per-test results.

use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Listing {
    tests: Vec<String>,
}

#[derive(Deserialize)]
struct Report {
    tests: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    name: String,
    status: String,
    duration_ms: u64,
    output: Option<String>,
}

pub(super) async fn discover(root: &Path) -> Result<Catalog> {
    // Avoid requiring K on workspaces that have no recognizable K test sources.
    if !has_tests(root) {
        return Ok(Catalog::default());
    }
    let names = list(root, Path::new("."), None).await?;
    let mut source_text = BTreeMap::new();
    let cases = names
        .into_iter()
        .filter_map(|label| {
            let (file, name) = case_name(&label);
            let path = workspace_path(root, root, Path::new(file))?;
            let line = source_text
                .entry(path.clone())
                .or_insert_with(|| std::fs::read_to_string(root.join(&path)).ok())
                .as_deref()
                .and_then(|text| definition_line(text, name));
            let location = line.map(|line| Location {
                path: path.clone(),
                line,
                column: 0,
            });
            let mut case = Case::new(root, Suite::K(path), name.to_owned(), location);
            if name.is_empty() {
                case.label = "main".into();
            }
            Some(case)
        })
        .collect();
    Ok(Catalog {
        cases,
        ..Catalog::default()
    })
}

fn case_name(label: &str) -> (&str, &str) {
    if let Some(separator) = label.rfind(".k::") {
        (&label[..separator + 2], &label[separator + 4..])
    } else {
        (label, "")
    }
}

fn definition_line(source: &str, name: &str) -> Option<usize> {
    let leaf = name
        .rsplit(['.', ':'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("main");
    let pattern = format!("fn {leaf}");
    source.lines().position(|line| {
        line.trim_start()
            .strip_prefix("async ")
            .unwrap_or(line.trim_start())
            .strip_prefix(&pattern)
            .is_some_and(|after| after.trim_start().starts_with('('))
    })
}

fn has_tests(root: &Path) -> bool {
    let mut queue = vec![root.to_owned()];
    while let Some(directory) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || name.starts_with("build-")
                || matches!(
                    name.as_ref(),
                    "build" | "third_party" | "node_modules" | "target" | "bin" | "obj"
                )
            {
                continue;
            }
            if let Ok(kind) = entry.file_type() {
                if kind.is_dir() {
                    queue.push(entry.path());
                } else if kind.is_file()
                    && (name.ends_with("_test.k")
                        || (name.starts_with("test_") && name.ends_with(".k")))
                {
                    return true;
                }
            }
        }
    }
    false
}

async fn list(root: &Path, file: &Path, filter: Option<&str>) -> Result<Vec<String>> {
    let mut invocation = vec![
        "test".into(),
        root.join(file).into_os_string(),
        "--list".into(),
        "--json".into(),
    ];
    if let Some(filter) = filter {
        invocation.extend(["--filter".into(), filter.into()]);
    }
    let result = command(root, "k", &invocation).await?;
    require_success("k test --list", &result)?;
    let report: Listing =
        serde_json::from_slice(&result.stdout).context("Invalid K test listing")?;
    Ok(report.tests)
}

pub(super) async fn run(
    root: &Path,
    file: &Path,
    names: &[&str],
    all: bool,
) -> Result<Vec<(String, TestResult)>> {
    let mut results = Vec::new();
    if all {
        results.extend(run_file(root, file, None).await?);
    } else {
        for name in names {
            let selection = list(root, file, Some(name)).await?;
            if selection.len() != 1 || case_name(&selection[0]).1 != *name {
                results.push((
                    (*name).to_owned(),
                    TestResult::error("K's runner uses substring filters. Run all tests in this file when names overlap, or refresh the test list if the file changed.".into()),
                ));
                continue;
            }
            results.extend(run_file(root, file, Some(name)).await?);
        }
    }
    Ok(results)
}

async fn run_file(
    root: &Path,
    file: &Path,
    filter: Option<&str>,
) -> Result<Vec<(String, TestResult)>> {
    let absolute = root.join(file);
    let mut invocation = vec![
        "test".into(),
        absolute.as_os_str().to_owned(),
        "--json".into(),
        "--debug".into(),
        "-v".into(),
    ];
    if let Some(filter) = filter {
        invocation.extend(["--filter".into(), filter.into()]);
    }
    let result = command(root, "k", &invocation).await?;
    let report: Report = serde_json::from_slice(&result.stdout)
        .with_context(|| format!("K test produced no results:\n{}", output_text(&result)))?;
    ensure!(
        !report.tests.is_empty(),
        "K returned no results. Refresh the test list."
    );
    Ok(report
        .tests
        .into_iter()
        .map(|row| {
            let name = case_name(&row.name).1.to_owned();
            let outcome = match row.status.as_str() {
                "ok" => Outcome::Passed,
                "failed" => Outcome::Failed,
                "skipped" => Outcome::Skipped,
                _ => Outcome::Error,
            };
            let details = row.output.unwrap_or_default();
            let place = details.lines().find_map(|line| {
                let (_, place) = line.rsplit_once(" (")?;
                let (file, line) = place.strip_suffix(')')?.rsplit_once(':')?;
                location(root, root, file, line.parse().ok()?, 1)
            });
            let mut report = TestResult::from_output(outcome, details);
            report.duration = Some(Duration::from_millis(row.duration_ms));
            report.location = place;
            (name, report)
        })
        .collect())
}
