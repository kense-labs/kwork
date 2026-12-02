//! Standard libtest and rustdoc harnesses exposed by Cargo.

use super::*;
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Target {
    package: String,
    name: String,
    selector: &'static str,
    directory: PathBuf,
}

impl Target {
    pub(super) fn label(&self) -> String {
        let kind = self.selector.trim_start_matches("--");
        format!("Rust · {} · {} ({kind})", self.package, self.name)
    }

    fn command(&self) -> Vec<OsString> {
        let mut invocation = args(&[
            "test",
            "--color",
            "never",
            "--package",
            &self.package,
            self.selector,
        ]);
        if !matches!(self.selector, "--lib" | "--doc") {
            invocation.push(self.name.clone().into());
        }
        invocation
    }
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: PathBuf,
    targets: Vec<MetadataTarget>,
}

#[derive(Deserialize)]
struct MetadataTarget {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
    doctest: bool,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

fn selector(kind: &[String]) -> Option<&'static str> {
    match kind.first()?.as_str() {
        "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro" => Some("--lib"),
        "bin" => Some("--bin"),
        "example" => Some("--example"),
        "test" => Some("--test"),
        _ => None,
    }
}

pub(super) async fn discover(root: &Path) -> Result<Catalog> {
    let meta = command(
        root,
        "cargo",
        &args(&["metadata", "--no-deps", "--format-version", "1"]),
    )
    .await?;
    require_success("cargo metadata", &meta)?;
    let metadata: Metadata = serde_json::from_slice(&meta.stdout)?;
    let build = command(
        root,
        "cargo",
        &args(&[
            "test",
            "--workspace",
            "--no-run",
            "--color",
            "never",
            "--message-format=json",
        ]),
    )
    .await?;
    if !build.status.success() {
        let diagnostics = String::from_utf8_lossy(&build.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter_map(|event| event["message"]["rendered"].as_str().map(str::to_owned))
            .collect::<String>();
        anyhow::bail!(
            "cargo test --no-run failed\n{}",
            limit_details(&format!(
                "{diagnostics}\n{}",
                String::from_utf8_lossy(&build.stderr)
            ))
        );
    }
    let harnesses = String::from_utf8_lossy(&build.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| {
            event["reason"] == "compiler-artifact"
                && event["profile"]["test"] == true
                && event["executable"].is_string()
        })
        .filter_map(|event| {
            Some((
                event["package_id"].as_str()?.to_owned(),
                event["target"]["src_path"].as_str()?.to_owned(),
            ))
        })
        .collect::<BTreeSet<_>>();
    let mut catalog = Catalog::default();
    for package in metadata.packages {
        let directory = package
            .manifest_path
            .parent()
            .context("Cargo returned an invalid manifest path")?;
        let manifest: toml::Value =
            toml::from_str(&std::fs::read_to_string(&package.manifest_path)?)?;
        for target in package.targets {
            let Some(kind) = selector(&target.kind) else {
                continue;
            };
            let compiled = target
                .src_path
                .to_str()
                .is_some_and(|path| harnesses.contains(&(package.id.clone(), path.to_owned())));
            for selection in [
                compiled.then_some(kind),
                (kind == "--lib" && target.doctest).then_some("--doc"),
            ]
            .into_iter()
            .flatten()
            {
                if selection != "--doc" && custom_harness(&manifest, selection, &target.name) {
                    continue;
                }
                let suite = Target {
                    package: package.name.clone(),
                    name: target.name.clone(),
                    selector: selection,
                    directory: directory.to_owned(),
                };
                match list(root, suite.clone(), &target.src_path).await {
                    Ok(cases) => catalog.cases.extend(cases),
                    Err(error) => catalog
                        .warnings
                        .push(format!("{}: {error:#}", suite.label())),
                }
            }
        }
    }
    Ok(catalog)
}

fn custom_harness(manifest: &toml::Value, selector: &str, name: &str) -> bool {
    let section = manifest.get(selector.trim_start_matches("--"));
    let target = if selector == "--lib" {
        section
    } else {
        section
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .find(|target| target.get("name").and_then(toml::Value::as_str) == Some(name))
    };
    target
        .and_then(|target| target.get("harness"))
        .and_then(toml::Value::as_bool)
        == Some(false)
}

async fn list(root: &Path, suite: Target, source: &Path) -> Result<Vec<Case>> {
    let mut invocation = suite.command();
    invocation.extend(args(&["--", "--list", "--format", "terse"]));
    let output = command(root, "cargo", &invocation).await?;
    require_success("cargo test --list", &output)?;
    let source = workspace_path(root, &suite.directory, source);
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(|name| {
            let place = if suite.selector == "--doc" {
                doc_location(root, &suite.directory, name)
            } else {
                source
                    .as_ref()
                    .and_then(|path| definition(root, path, name))
                    .map(|(path, line)| Location {
                        path,
                        line,
                        column: 0,
                    })
            };
            Case::new(root, Suite::Cargo(suite.clone()), name.to_owned(), place)
        })
        .collect())
}

fn definition(root: &Path, main: &Path, name: &str) -> Option<(PathBuf, usize)> {
    let (prefix, leaf) = name.rsplit_once("::").unwrap_or(("", name));
    let module = prefix.replace("::", "/");
    let parent = main.parent()?;
    let mut candidates = vec![main.to_owned()];
    if !module.is_empty() {
        candidates.extend([
            parent.join(format!("{module}.rs")),
            parent.join(&module).join("mod.rs"),
        ]);
    }
    let needle = format!("fn {leaf}");
    candidates
        .into_iter()
        .filter_map(|path| {
            let source = std::fs::read_to_string(root.join(&path)).ok()?;
            let line = source.lines().position(|line| {
                line.split_once(&needle)
                    .is_some_and(|(_, rest)| rest.starts_with('('))
            })?;
            Some((path, line))
        })
        .next()
}

fn doc_location(root: &Path, base: &Path, name: &str) -> Option<Location> {
    let (file, name) = name.split_once(" - ")?;
    let (_, line) = name.rsplit_once("(line ")?;
    location(root, base, file, line.strip_suffix(')')?.parse().ok()?, 1)
}

pub(super) async fn run(
    root: &Path,
    target: &Target,
    names: &[&str],
    all: bool,
) -> Result<Vec<(String, TestResult)>> {
    let mut results = Vec::new();
    if all {
        results.extend(run_tests(root, target, names, None).await?);
    } else {
        for name in names {
            results.extend(run_tests(root, target, &[*name], Some(name)).await?);
        }
    }
    Ok(results)
}

async fn run_tests(
    root: &Path,
    target: &Target,
    names: &[&str],
    exact: Option<&str>,
) -> Result<Vec<(String, TestResult)>> {
    let mut invocation = target.command();
    invocation.extend(args(&["--", "--format", "pretty"]));
    if let Some(name) = exact {
        invocation.extend(args(&["--exact", "--", name]));
    }
    let output = command(root, "cargo", &invocation).await?;
    let text = String::from_utf8_lossy(&output.stdout);
    let summary = text
        .lines()
        .filter_map(|line| {
            let (name, status) = line.strip_prefix("test ")?.rsplit_once(" ... ")?;
            let outcome = match status {
                "ok" => Outcome::Passed,
                "FAILED" => Outcome::Failed,
                value if value.starts_with("ignored") => Outcome::Skipped,
                _ => return None,
            };
            Some((name, (outcome, status)))
        })
        .collect::<BTreeMap<_, _>>();
    let mut results = Vec::new();
    for name in names {
        let Some(&(outcome, status)) = summary.get(name) else {
            results.push(((*name).to_owned(), TestResult::error(output_text(&output))));
            continue;
        };
        let mut details = String::new();
        let mut place = None;
        if outcome == Outcome::Failed {
            let heading = format!("---- {name} stdout ----");
            details = text.split_once(&heading).map_or_else(
                || output_text(&output),
                |(_, output)| {
                    output
                        .trim_start()
                        .lines()
                        .take_while(|line| {
                            !line.starts_with("---- ")
                                && *line != "failures:"
                                && !line.starts_with("test result:")
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            );
            place = details
                .lines()
                .find_map(|line| {
                    let (_, rest) = line.split_once("panicked at ")?;
                    let mut coordinates = rest.trim_end_matches(':').rsplitn(3, ':');
                    let column = coordinates.next()?.parse().ok()?;
                    let line = coordinates.next()?.parse().ok()?;
                    location(root, &target.directory, coordinates.next()?, line, column)
                })
                .or_else(|| doc_location(root, &target.directory, name));
        } else if outcome == Outcome::Skipped {
            details = status.to_owned();
        }
        let mut report = TestResult::from_output(outcome, details);
        report.location = place;
        results.push(((*name).to_owned(), report));
    }
    Ok(results)
}
