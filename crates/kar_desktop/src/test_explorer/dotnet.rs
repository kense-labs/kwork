//! Discover VSTest and Microsoft.Testing.Platform projects and frameworks.

use super::*;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Target {
    project: PathBuf,
    framework: String,
    configuration: Configuration,
    mtp: bool,
}

impl Target {
    pub(super) fn label(&self, root: &Path) -> String {
        format!(
            ".NET · {} · {}",
            crate::dotnet_project::relative(root, &self.project).display(),
            self.framework
        )
    }
}

pub(super) async fn discover(root: &Path, settings: &DiscoverySettings) -> Result<Catalog> {
    let projects =
        crate::dotnet_project::test_projects(root, settings.dotnet_scope.as_deref()).await?;
    let mut catalog = Catalog::default();
    for project in projects {
        let result = async {
            let outer = properties(root, &project, settings.configuration, None).await?;
            let frameworks = outer["TargetFrameworks"]
                .as_str()
                .filter(|value| !value.is_empty())
                .or_else(|| outer["TargetFramework"].as_str())
                .unwrap_or_default();
            let mut cases = Vec::new();
            for framework in frameworks
                .split(';')
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                let props = if frameworks == outer["TargetFramework"].as_str().unwrap_or_default() {
                    outer.clone()
                } else {
                    properties(root, &project, settings.configuration, Some(framework)).await?
                };
                let test = is_enabled(&props["IsTestProject"])
                    || package(&props, "Microsoft.NET.Test.Sdk");
                let mtp = is_enabled(&props["IsTestingPlatformApplication"])
                    || is_enabled(&props["EnableMSTestRunner"])
                    || is_enabled(&props["UseMicrosoftTestingPlatformRunner"]);
                if !test && !mtp {
                    continue;
                }
                if !cfg!(windows)
                    && (framework.contains("-windows")
                        || props["TargetFrameworkIdentifier"] == ".NETFramework")
                {
                    catalog.warnings.push(format!(
                        "{} ({framework}): tests require Windows.",
                        crate::dotnet_project::relative(root, &project).display()
                    ));
                    continue;
                }
                let target = Target {
                    project: project.clone(),
                    framework: framework.into(),
                    configuration: settings.configuration,
                    mtp,
                };
                match list(root, target, &props).await {
                    Ok(list) => cases.extend(list),
                    Err(error) => catalog.warnings.push(format!(
                        "{} ({framework}): {error:#}",
                        crate::dotnet_project::relative(root, &project).display()
                    )),
                }
            }
            Ok::<_, anyhow::Error>(cases)
        }
        .await;
        match result {
            Ok(cases) => catalog.cases.extend(cases),
            Err(error) => catalog.warnings.push(format!(
                "{}: {error:#}",
                crate::dotnet_project::relative(root, &project).display()
            )),
        }
    }
    Ok(catalog)
}

fn is_enabled(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

async fn properties(
    root: &Path,
    project: &Path,
    configuration: Configuration,
    framework: Option<&str>,
) -> Result<Value> {
    let mut invocation = vec!["msbuild".into(), project.as_os_str().to_owned(), "-nologo".into(),
        format!("-property:Configuration={}", configuration.name()).into(),
        "-getProperty:TargetFramework,TargetFrameworks,TargetFrameworkIdentifier,TargetPath,IsTestProject,IsTestingPlatformApplication,EnableMSTestRunner,UseMicrosoftTestingPlatformRunner,VSTestSetting".into(), "-getItem:PackageReference".into()];
    if let Some(framework) = framework {
        invocation.push(format!("-property:TargetFramework={framework}").into());
    }
    let output = command(root, "dotnet", &invocation).await?;
    require_success("dotnet msbuild", &output)?;
    let mut result: Value =
        serde_json::from_slice(&output.stdout).context("Invalid MSBuild properties")?;
    let packages = result["Items"]["PackageReference"].take();
    let mut properties = result["Properties"].take();
    properties["packages"] = packages;
    Ok(properties)
}

fn package(props: &Value, name: &str) -> bool {
    props["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|package| {
            package["Identity"]
                .as_str()
                .is_some_and(|identity| identity.eq_ignore_ascii_case(name))
        })
}

fn assembly<'a>(target: &'a Target, props: &Value) -> Result<(PathBuf, Option<PathBuf>)> {
    let path = props["TargetPath"]
        .as_str()
        .filter(|path| !path.is_empty())
        .context("MSBuild did not return the test assembly path")?;
    let parent = target
        .project
        .parent()
        .context("Invalid test project path")?;
    let settings = props["VSTestSetting"]
        .as_str()
        .filter(|path| !path.is_empty())
        .map(|path| parent.join(path));
    Ok((parent.join(path), settings))
}

async fn build(root: &Path, target: &Target) -> Result<()> {
    let mut invocation = crate::dotnet_project::build_arguments(
        &target.project,
        target.configuration,
        Some(&target.framework),
    );
    invocation.push("--disable-build-servers".into());
    let output = command(root, "dotnet", &invocation).await?;
    require_success("dotnet build", &output)
}

fn vstest(target: &Target, props: &Value) -> Result<Vec<OsString>> {
    let (assembly, settings) = assembly(target, props)?;
    let mut invocation = vec!["vstest".into(), assembly.into_os_string()];
    if let Some(settings) = settings {
        invocation.push(format!("/Settings:{}", settings.display()).into());
    }
    Ok(invocation)
}

async fn list(root: &Path, target: Target, props: &Value) -> Result<Vec<Case>> {
    build(root, &target).await?;
    if target.mtp {
        let (assembly, settings) = assembly(&target, props)?;
        return Ok(
            mtp::collect(root, &assembly, settings.as_deref(), None, true)
                .await?
                .into_iter()
                .map(|(uid, node)| {
                    let place = mtp::source(root, &node);
                    let label = node["display-name"].as_str().unwrap_or(&uid).to_owned();
                    let mut case = Case::new(root, Suite::Dotnet(target.clone()), uid, place);
                    case.label = label;
                    if let Some(class) = node["location.type"].as_str() {
                        case.label = format!("{class}.{}", case.label);
                    }
                    case.mtp_node = Some(Arc::new(node));
                    case
                })
                .collect(),
        );
    }
    let temp = tempfile::tempdir()?;
    let result = temp.path().join("names.txt");
    let mut invocation = vstest(&target, props)?;
    invocation.extend([
        "/ListFullyQualifiedTests".into(),
        format!("/ListTestsTargetPath:{}", result.display()).into(),
    ]);
    let output = command(root, "dotnet", &invocation).await?;
    require_success("dotnet vstest discovery", &output)?;
    let names = std::fs::read_to_string(result).with_context(|| {
        format!(
            "VSTest did not return the test selection list\n{}",
            output_text(&output)
        )
    })?;
    Ok(names
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|name| !name.is_empty())
        .map(|name| Case::new(root, Suite::Dotnet(target.clone()), name.to_owned(), None))
        .collect())
}

fn exact_filter(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| {
            let mut expression = String::from("FullyQualifiedName=");
            for ch in name.chars() {
                match ch {
                    ',' => expression.push_str("%2C"),
                    '%' => expression.push_str("%25"),
                    '\\' | '(' | ')' | '&' | '|' | '=' | '!' | '~' => {
                        expression.push('\\');
                        expression.push(ch);
                    }
                    _ => expression.push(ch),
                }
            }
            expression
        })
        .collect::<Vec<_>>()
        .join("|")
}

pub(super) async fn run(
    root: &Path,
    target: &Target,
    cases: &[&Case],
    all: bool,
) -> Result<Vec<(String, TestResult)>> {
    build(root, target).await?;
    let props = properties(
        root,
        &target.project,
        target.configuration,
        Some(&target.framework),
    )
    .await?;
    if target.mtp {
        let (assembly, settings) = assembly(target, &props)?;
        let nodes = cases
            .iter()
            .map(|case| {
                case.mtp_node
                    .as_deref()
                    .context("Missing Microsoft.Testing.Platform test information")
            })
            .collect::<Result<Vec<_>>>()?;
        let selection = (!all).then_some(nodes.as_slice());
        return Ok(mtp::results(
            root,
            mtp::collect(root, &assembly, settings.as_deref(), selection, false).await?,
        ));
    }
    let names = cases
        .iter()
        .map(|case| case.key.name.as_str())
        .collect::<Vec<_>>();
    let temp = tempfile::tempdir()?;
    let mut invocation = vstest(target, &props)?;
    invocation.extend([
        "/Logger:trx;LogFileName=results.trx".into(),
        format!("/ResultsDirectory:{}", temp.path().display()).into(),
    ]);
    if !all {
        invocation.push(format!("/TestCaseFilter:{}", exact_filter(&names)).into());
    }
    let output = command(root, "dotnet", &invocation).await?;
    let text = std::fs::read_to_string(temp.path().join("results.trx")).with_context(|| {
        format!(
            "VSTest did not write a TRX report\n{}",
            output_text(&output)
        )
    })?;
    parse_trx(root, &names, &text, &output_text(&output))
}

fn parse_trx(
    root: &Path,
    names: &[&str],
    text: &str,
    log: &str,
) -> Result<Vec<(String, TestResult)>> {
    let doc = roxmltree::Document::parse(text).context("Invalid VSTest TRX report")?;
    let definitions = doc
        .descendants()
        .filter(|node| node.has_tag_name("UnitTest"))
        .filter_map(|node| {
            let method = node
                .children()
                .find(|child| child.has_tag_name("TestMethod"))?;
            let class = method.attribute("className")?.split(',').next()?;
            Some((
                node.attribute("id")?,
                format!("{class}.{}", method.attribute("name")?),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let mut results: BTreeMap<String, TestResult> = BTreeMap::new();
    for node in doc
        .descendants()
        .filter(|node| node.has_tag_name("UnitTestResult"))
    {
        let Some(name) = node
            .attribute("testId")
            .and_then(|id| definitions.get(id))
            .filter(|name| names.contains(&name.as_str()))
        else {
            continue;
        };
        let outcome = match node.attribute("outcome") {
            Some("Passed") => Outcome::Passed,
            Some("Failed" | "Timeout") => Outcome::Failed,
            Some("NotExecuted" | "Skipped" | "Inconclusive") => Outcome::Skipped,
            Some("Aborted") => Outcome::Cancelled,
            _ => Outcome::Error,
        };
        let details = node
            .descendants()
            .filter(|child| {
                child.is_element()
                    && matches!(
                        child.tag_name().name(),
                        "Message" | "StackTrace" | "StdOut" | "StdErr"
                    )
            })
            .filter_map(|child| child.text())
            .collect::<Vec<_>>()
            .join("\n");
        let place = stack_location(root, &details);
        let duration = node.attribute("duration").and_then(|value| {
            let mut units = value.rsplit(':');
            let seconds = units.next()?.parse::<f64>().ok()?;
            let minutes = units.next()?.parse::<f64>().ok()?;
            let hours = units.next()?.parse::<f64>().ok()?;
            Duration::try_from_secs_f64(hours * 3600.0 + minutes * 60.0 + seconds).ok()
        });
        let report = results
            .entry(name.clone())
            .or_insert_with(|| TestResult::from_output(Outcome::Skipped, String::new()));
        // A parameterized method may have several result rows. Report the most severe outcome.
        if severity(outcome) >= severity(report.outcome) {
            report.outcome = outcome;
            if place.is_some() {
                report.location = place;
            }
        }
        if let Some(duration) = duration {
            report.duration = Some(report.duration.unwrap_or_default().saturating_add(duration));
        }
        if !details.trim().is_empty() {
            let label = node.attribute("testName").unwrap_or(name);
            report.details = limit_details(&format!("{}\n{label}\n{details}", report.details));
        }
    }
    Ok(names
        .iter()
        .map(|name| {
            let result = results.remove(*name).unwrap_or_else(|| {
                TestResult::error(format!(
                    "VSTest did not report this test. Refresh the test list.\n\n{log}"
                ))
            });
            ((*name).to_owned(), result)
        })
        .collect())
}

pub(super) fn stack_location(root: &Path, details: &str) -> Option<Location> {
    details.lines().find_map(|line| {
        let (_, place) = line.rsplit_once(" in ")?;
        let (file, line) = place.rsplit_once(":line ")?;
        location(root, root, file, line.trim().parse().ok()?, 1)
    })
}

fn severity(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Failed => 4,
        Outcome::Error => 3,
        Outcome::Cancelled => 2,
        Outcome::Passed => 1,
        Outcome::Skipped => 0,
    }
}
