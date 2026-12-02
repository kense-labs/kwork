//! Test discovery and execution for the workspace toolchains.

mod cargo;
mod cmake;
mod dotnet;
mod klang;
mod mtp;

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::{Component, Path, PathBuf},
    process::{Output, Stdio},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use tokio::{io::AsyncReadExt, process::Command};
use uuid::Uuid;

use crate::{
    dotnet_project::Configuration,
    kar_bridge::{KarBridgeEvent, augmented_path_os},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Location {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Suite {
    Cargo(cargo::Target),
    CTest,
    K(PathBuf),
    Dotnet(dotnet::Target),
}

impl Suite {
    fn label(&self, root: &Path) -> String {
        match self {
            Self::Cargo(target) => target.label(),
            Self::CTest => "CTest".to_owned(),
            Self::K(file) => format!("K · {}", file.display()),
            Self::Dotnet(target) => target.label(root),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TestKey {
    suite: Suite,
    name: String,
}

impl TestKey {
    pub(crate) fn same_group(&self, other: &Self) -> bool {
        self.suite == other.suite
    }
}

#[derive(Clone, Debug)]
pub struct Case {
    pub(crate) key: TestKey,
    pub(crate) label: String,
    pub(crate) group: String,
    pub(crate) location: Option<Location>,
    mtp_node: Option<Arc<serde_json::Value>>,
}

impl Case {
    fn new(root: &Path, suite: Suite, name: String, location: Option<Location>) -> Self {
        Self {
            group: suite.label(root),
            label: name.clone(),
            key: TestKey { suite, name },
            location,
            mtp_node: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Passed,
    Failed,
    Skipped,
    Error,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct TestResult {
    pub(crate) outcome: Outcome,
    pub(crate) duration: Option<Duration>,
    pub(crate) details: String,
    pub(crate) location: Option<Location>,
}

impl TestResult {
    fn from_output(outcome: Outcome, details: String) -> Self {
        Self {
            outcome,
            duration: None,
            details: limit_details(&details),
            location: None,
        }
    }

    pub fn error(details: String) -> Self {
        Self::from_output(Outcome::Error, details)
    }

    pub fn cancelled() -> Self {
        Self::from_output(Outcome::Cancelled, String::new())
    }
}

#[derive(Clone, Debug)]
pub struct DiscoverySettings {
    pub dotnet_scope: Option<PathBuf>,
    pub configuration: Configuration,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub cases: Vec<Case>,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub enum Job {
    Discover(DiscoverySettings),
    Run {
        selected: BTreeSet<TestKey>,
        catalog: Vec<Case>,
        entire_groups: bool,
    },
}

#[derive(Clone, Debug)]
pub enum Update {
    Catalog(Catalog),
    Results(Vec<(TestKey, TestResult)>),
    Finished {
        cancelled: bool,
        error: Option<String>,
    },
}

pub(crate) async fn work(
    workspace: &Path,
    id: Uuid,
    job: Job,
    events: &async_channel::Sender<KarBridgeEvent>,
) -> Result<()> {
    let send = |update| {
        events.send(KarBridgeEvent::TestExplorer {
            workspace: workspace.to_owned(),
            id,
            update,
        })
    };
    let root = workspace
        .canonicalize()
        .context("Could not open the test workspace")?;
    let workspace = root.as_path();
    match job {
        Job::Discover(settings) => {
            send(Update::Catalog(discover(workspace, &settings).await)).await?
        }
        Job::Run {
            selected,
            catalog,
            entire_groups,
        } => {
            let mut suites = BTreeMap::<_, Vec<_>>::new();
            for case in catalog {
                suites.entry(case.key.suite.clone()).or_default().push(case);
            }
            for (suite, cases) in suites {
                let selected_cases = cases
                    .iter()
                    .filter(|case| selected.contains(&case.key))
                    .collect::<Vec<_>>();
                let requested = selected_cases
                    .iter()
                    .map(|case| case.key.name.as_str())
                    .collect::<Vec<_>>();
                if requested.is_empty() {
                    continue;
                }
                let all = entire_groups && requested.len() == cases.len();
                let results = match &suite {
                    Suite::Cargo(target) => cargo::run(workspace, target, &requested, all).await,
                    Suite::CTest => cmake::run(workspace, &requested, all).await,
                    Suite::K(file) => klang::run(workspace, file, &requested, all).await,
                    Suite::Dotnet(target) => {
                        dotnet::run(workspace, target, &selected_cases, all).await
                    }
                };
                let results = match results {
                    Ok(results) => results,
                    Err(error) => requested
                        .iter()
                        .map(|name| ((*name).to_owned(), TestResult::error(format!("{error:#}"))))
                        .collect(),
                };
                let results = results
                    .into_iter()
                    .map(|(name, result)| {
                        (
                            TestKey {
                                suite: suite.clone(),
                                name,
                            },
                            result,
                        )
                    })
                    .collect();
                send(Update::Results(results)).await?;
            }
        }
    }
    Ok(())
}

async fn discover(workspace: &Path, settings: &DiscoverySettings) -> Catalog {
    let (cargo, cmake, klang, dotnet) = tokio::join!(
        async {
            if workspace.join("Cargo.toml").is_file() {
                cargo::discover(workspace).await
            } else {
                Ok(Catalog::default())
            }
        },
        async {
            if workspace.join("CMakeLists.txt").is_file() {
                cmake::discover(workspace).await
            } else {
                Ok(Catalog::default())
            }
        },
        klang::discover(workspace),
        dotnet::discover(workspace, settings),
    );
    let mut catalog = Catalog::default();
    for (tool, result) in [
        ("Cargo", cargo),
        ("CTest", cmake),
        ("K", klang),
        (".NET", dotnet),
    ] {
        match result {
            Ok(result) => {
                catalog.cases.extend(result.cases);
                catalog.warnings.extend(result.warnings);
            }
            Err(error) => catalog.warnings.push(format!("{tool}: {error:#}")),
        }
    }
    catalog
        .cases
        .sort_by(|a, b| (&a.group, &a.label, &a.key).cmp(&(&b.group, &b.label, &b.key)));
    catalog.cases.dedup_by(|a, b| a.key == b.key);
    catalog.warnings.sort();
    catalog
}

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn tool_command(root: &Path, program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(root)
        .env("PATH", augmented_path_os())
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    if program == "dotnet" {
        crate::dotnet_project::configure_app_host(&mut command);
        command
            .env("DOTNET_NOLOGO", "1")
            .env("DOTNET_CLI_UI_LANGUAGE", "en-US")
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .env("TESTINGPLATFORM_TELEMETRY_OPTOUT", "1");
    }
    command
}

struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(id) = self.0 {
            // The positive child PID is the group established by process_group(0).
            // Stop its test hosts/compilers too when the user cancels.
            use nix::{
                sys::signal::{Signal, killpg},
                unistd::Pid,
            };
            let _ = killpg(Pid::from_raw(id as i32), Signal::SIGKILL);
        }
    }
}

async fn command(root: &Path, program: &str, args: &[OsString]) -> Result<Output> {
    let mut child = tool_command(root, program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Could not start {program}"))?;
    let mut group = ProcessGroup(child.id());
    let stdout = child.stdout.take().context("Missing tool stdout")?;
    let stderr = child.stderr.take().context("Missing tool stderr")?;
    let (stdout, stderr, status) = tokio::time::timeout(Duration::from_secs(600), async {
        tokio::try_join!(read_output(stdout), read_output(stderr), async {
            child
                .wait()
                .await
                .context("Could not wait for the test tool")
        })
    })
    .await
    .with_context(|| format!("{program} timed out"))??;
    group.0 = None;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

async fn read_output(reader: impl tokio::io::AsyncRead + Unpin) -> Result<Vec<u8>> {
    const MAX_CAPTURE: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    reader.take(MAX_CAPTURE + 1).read_to_end(&mut bytes).await?;
    ensure!(
        bytes.len() as u64 <= MAX_CAPTURE,
        "Test-tool output exceeded 32 MiB"
    );
    Ok(bytes)
}

fn require_success(program: &str, result: &Output) -> Result<()> {
    ensure!(
        result.status.success(),
        "{program} exited with {}\n{}",
        result.status,
        output_text(result)
    );
    Ok(())
}

fn output_text(result: &Output) -> String {
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    limit_details(&format!("{}\n{}", stdout.trim(), stderr.trim()))
}

fn limit_details(value: &str) -> String {
    const LIMIT: usize = 18_000;
    if value.len() <= LIMIT {
        return value.trim().to_owned();
    }
    format!(
        "{}\n…\n{}",
        &value[..value.floor_char_boundary(LIMIT / 2)],
        &value[value.ceil_char_boundary(value.len() - LIMIT / 2)..]
    )
}

fn workspace_path(root: &Path, base: &Path, path: &Path) -> Option<PathBuf> {
    let absolute = base.join(path).canonicalize().ok()?;
    let relative = absolute.strip_prefix(root).ok()?;
    (absolute.is_file()
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_))))
    .then(|| relative.to_owned())
}

fn location(root: &Path, base: &Path, file: &str, line: usize, column: usize) -> Option<Location> {
    Some(Location {
        path: workspace_path(root, base, Path::new(file))?,
        line: line.checked_sub(1)?,
        column: column.saturating_sub(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires Cargo, CMake 3.21+, K, .NET 10, and MSTest packages"]
    async fn live_test_explorer_mixed_workspace_discovers_and_runs_all_toolchains() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        fixture(&root)?;
        let settings = DiscoverySettings {
            dotnet_scope: None,
            configuration: Configuration::Debug,
        };
        let catalog = discover(&root, &settings).await;
        ensure!(catalog.warnings.is_empty(), "{:?}", catalog.warnings);
        let select = |label: &str| -> Result<&Case> {
            catalog
                .cases
                .iter()
                .find(|case| case.label == label)
                .with_context(|| {
                    format!(
                        "Missing {label}; discovered: {:?}",
                        catalog
                            .cases
                            .iter()
                            .map(|case| &case.label)
                            .collect::<Vec<_>>()
                    )
                })
        };
        assert!(
            !catalog
                .cases
                .iter()
                .any(|case| case.label.contains("custom_harness"))
        );

        let single = [
            "module::passing",
            "probe.good+",
            "test_standalone",
            "TestFixture.Legacy.Passes",
            "TestFixture.Native.Row (2)",
        ];
        let keys = single
            .iter()
            .map(|name| select(name).map(|case| case.key.clone()))
            .collect::<Result<BTreeSet<_>>>()?;
        let results = run_selection(&root, &catalog, keys.clone()).await?;
        assert_eq!(results.len(), single.len());
        for key in keys {
            let result = &results[&key];
            assert_eq!(
                result.outcome,
                Outcome::Passed,
                "{key:?}: {}",
                result.details
            );
        }

        let keys = catalog.cases.iter().map(|case| case.key.clone()).collect();
        let results = run_selection(&root, &catalog, keys).await?;
        let failure_labels = [
            "module::fails",
            "probe.bad",
            "test_sum_detail",
            "TestFixture.Legacy.Fails",
            "TestFixture.Native.Row (1)",
        ];
        for label in failure_labels {
            let report = &results[&select(label)?.key];
            assert_eq!(
                report.outcome,
                Outcome::Failed,
                "{label}: {}",
                report.details
            );
            assert!(!report.details.is_empty(), "{label}");
        }
        for label in [
            "module::fails",
            "test_sum_detail",
            "TestFixture.Legacy.Fails",
            "TestFixture.Native.Row (1)",
        ] {
            let place = results[&select(label)?.key]
                .location
                .as_ref()
                .with_context(|| format!("Missing location for {label}"))?;
            assert!(root.join(&place.path).is_file());
        }
        assert_eq!(
            results[&select("module::later")?.key].outcome,
            Outcome::Skipped
        );
        assert_eq!(
            results[&select("TestFixture.Legacy.Skip")?.key].outcome,
            Outcome::Skipped
        );
        assert!(
            catalog
                .cases
                .iter()
                .any(|case| case.label.contains(" - documentation (line"))
        );
        assert_eq!(results[&select("test_sum")?.key].outcome, Outcome::Passed);

        let retry = [
            select("module::fails")?.key.clone(),
            select("test_sum_detail")?.key.clone(),
        ]
        .into_iter()
        .collect();
        std::fs::write(
            root.join("arithmetic_test.k"),
            "fn test_sum() { assert(true) }\nfn test_sum_detail() { assert(true) }\nfn test_standalone() {}\n",
        )?;
        let results = run_selection(&root, &catalog, retry).await?;
        assert_eq!(
            results[&select("module::fails")?.key].outcome,
            Outcome::Failed
        );
        assert_eq!(
            results[&select("test_sum_detail")?.key].outcome,
            Outcome::Passed
        );
        let collision = run_selection(
            &root,
            &catalog,
            [select("test_sum")?.key.clone()].into_iter().collect(),
        )
        .await?;
        assert_eq!(collision[&select("test_sum")?.key].outcome, Outcome::Error);
        Ok(())
    }

    fn fixture(root: &Path) -> Result<()> {
        for directory in ["src", "tests", "legacy", "native"] {
            std::fs::create_dir(root.join(directory))?;
        }
        std::fs::write(
            root.join("Cargo.toml"),
            r#"
[package]
name = "kwork-test-explorer-probe"
version = "0.1.0"
edition = "2024"
[[test]]
name = "custom"
harness = false
"#,
        )?;
        std::fs::write(
            root.join("src/lib.rs"),
            r#"
/// ```
/// assert_eq!(2 + 2, 4);
/// ```
pub fn documentation() {}
#[cfg(test)]
mod module {
    #[test] fn passing() {}
    #[test] fn fails() { panic!("rust probe failed"); }
    #[test] #[ignore] fn later() {}
}
"#,
        )?;
        std::fs::write(
            root.join("tests/custom.rs"),
            "fn main() { panic!(\"custom_harness must stay idle\"); }\n",
        )?;
        std::fs::write(
            root.join("CMakeLists.txt"),
            r#"
cmake_minimum_required(VERSION 3.21)
project(Explorer LANGUAGES CXX)
enable_testing()
add_executable(probe probe.cpp)
add_test(NAME "probe.good+" COMMAND probe)
add_test(NAME "probe.bad" COMMAND probe break)
"#,
        )?;
        std::fs::write(
            root.join("probe.cpp"),
            "#include <iostream>\nint main(int argc, char**) { if (argc == 1) return 0; std::cerr << \"CPP probe failed\\n\"; return 1; }\n",
        )?;
        std::fs::write(
            root.join("arithmetic_test.k"),
            "fn test_sum() { assert(true) }\nfn test_sum_detail() { assert(1 + 1 == 18) }\nfn test_standalone() {}\n",
        )?;
        std::fs::write(
            root.join("legacy/Example.csproj"),
            r#"
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework><NuGetAudit>false</NuGetAudit></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.NET.Test.Sdk" Version="18.0.1" />
    <PackageReference Include="MSTest.TestFramework" Version="4.0.2" />
    <PackageReference Include="MSTest.TestAdapter" Version="4.0.2" />
  </ItemGroup>
</Project>
"#,
        )?;
        std::fs::write(
            root.join("legacy/Legacy.cs"),
            r#"
using Microsoft.VisualStudio.TestTools.UnitTesting;
namespace TestFixture;
[TestClass] public class Legacy {
    [TestMethod] public void Passes() {}
    [TestMethod] public void Fails() { Assert.Fail("VSTest probe failed"); }
    [TestMethod, Ignore] public void Skip() {}
}
"#,
        )?;
        std::fs::write(
            root.join("native/Example.csproj"),
            r#"
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework><OutputType>Exe</OutputType>
    <EnableMSTestRunner>true</EnableMSTestRunner><NuGetAudit>false</NuGetAudit>
  </PropertyGroup>
  <ItemGroup><PackageReference Include="MSTest" Version="4.0.2" /></ItemGroup>
</Project>
"#,
        )?;
        std::fs::write(
            root.join("native/Native.cs"),
            r#"
using Microsoft.VisualStudio.TestTools.UnitTesting;
namespace TestFixture;
[TestClass] public class Native {
    [TestMethod, DataRow(1), DataRow(2)] public void Row(int value) { Assert.AreEqual(2, value); }
}
"#,
        )?;
        Ok(())
    }

    async fn run_selection(
        root: &Path,
        catalog: &Catalog,
        selected: BTreeSet<TestKey>,
    ) -> Result<BTreeMap<TestKey, TestResult>> {
        let (events, incoming) = async_channel::unbounded();
        work(
            root,
            Uuid::new_v4(),
            Job::Run {
                entire_groups: selected.len() == catalog.cases.len(),
                selected,
                catalog: catalog.cases.clone(),
            },
            &events,
        )
        .await?;
        let mut results = BTreeMap::new();
        while let Ok(event) = incoming.try_recv() {
            if let KarBridgeEvent::TestExplorer {
                update: Update::Results(rows),
                ..
            } = event
            {
                results.extend(rows);
            }
        }
        Ok(results)
    }
}
