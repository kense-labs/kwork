//! Solution membership and launch settings evaluated by the installed .NET SDK.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use futures::{StreamExt, stream};
use serde_json::Value;
use tokio::{process::Command, time};

use crate::kar_bridge::augmented_path_os;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Configuration {
    #[default]
    Debug,
    Release,
}

impl Configuration {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Release => "Release",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DotnetTarget {
    pub(crate) project: PathBuf,
    pub(crate) framework: String,
    pub(crate) assembly: PathBuf,
    pub(crate) working_directory: PathBuf,
    pub(crate) configuration: Configuration,
}

#[derive(Clone, Debug)]
pub struct DotnetInventory {
    pub(crate) scopes: Vec<PathBuf>,
    pub(crate) selected: Option<PathBuf>,
    pub(crate) projects: Vec<PathBuf>,
    pub(crate) targets: Vec<DotnetTarget>,
    pub(crate) warnings: Vec<String>,
}

pub(crate) fn is_solution(path: &Path) -> bool {
    matches!(
        path.extension().and_then(OsStr::to_str),
        Some("sln" | "slnx" | "slnf")
    )
}

pub(crate) fn is_project(path: &Path) -> bool {
    matches!(
        path.extension().and_then(OsStr::to_str),
        Some("csproj" | "fsproj" | "vbproj")
    )
}

pub(crate) fn has_manifest(root: &Path) -> bool {
    std::fs::read_dir(root)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            let path = entry.path();
            (is_solution(&path) || is_project(&path)) && path.is_file()
        })
}

fn find_scopes(workspace: &Path) -> Result<Vec<PathBuf>> {
    let mut solutions = std::fs::read_dir(workspace)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_solution(path) && path.is_file())
        .collect::<Vec<_>>();
    if !solutions.is_empty() {
        solutions.sort_unstable();
        return Ok(solutions);
    }
    let mut queue = vec![workspace.to_owned()];
    let mut projects = Vec::new();
    while let Some(directory) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if is_project(&path) && path.is_file() {
                projects.push(path);
            } else if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && !entry.file_name().to_string_lossy().starts_with('.')
                && !matches!(
                    entry.file_name().to_str(),
                    Some("bin" | "obj" | "packages" | "node_modules" | "target")
                )
            {
                queue.push(path);
            }
        }
    }
    projects.sort_unstable();
    Ok(projects)
}

pub(crate) async fn discover(
    workspace: &Path,
    requested: Option<&Path>,
    active_source: Option<&Path>,
    configuration: Configuration,
) -> Result<DotnetInventory> {
    let scopes = find_scopes(workspace).context("Could not list .NET solutions and projects")?;
    ensure!(
        !scopes.is_empty(),
        "No .NET solution or project was found in this workspace"
    );
    let selected = requested
        .filter(|path| scopes.iter().any(|scope| scope == path))
        .or_else(|| {
            active_source.and_then(|source| {
                scopes
                    .iter()
                    .find(|scope| scope.as_path() == source)
                    .map(PathBuf::as_path)
                    .or_else(|| {
                        scopes
                            .iter()
                            .filter(|scope| {
                                is_project(scope)
                                    && scope
                                        .parent()
                                        .is_some_and(|parent| source.starts_with(parent))
                            })
                            .max_by_key(|scope| scope.components().count())
                            .map(PathBuf::as_path)
                    })
            })
        })
        .or_else(|| (scopes.len() == 1).then(|| scopes[0].as_path()))
        .map(Path::to_owned);
    let mut inventory = DotnetInventory {
        scopes,
        selected,
        projects: Vec::new(),
        targets: Vec::new(),
        warnings: Vec::new(),
    };
    if let Some(selected) = &inventory.selected {
        inventory.projects = if is_solution(selected) {
            solution_projects(workspace, selected).await?
        } else {
            vec![selected.clone()]
        };
        let evaluated = stream::iter(inventory.projects.clone())
            .map(|project| async move {
                let result = targets(workspace, &project, configuration).await;
                (project, result)
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        for (project, result) in evaluated {
            match result {
                Ok((targets, windows_only)) => {
                    inventory.targets.extend(targets);
                    if windows_only {
                        inventory.warnings.push(format!(
                            "{} has a Windows-only executable target",
                            relative(workspace, &project).display()
                        ));
                    }
                }
                Err(error) => inventory.warnings.push(format!(
                    "{}: {error:#}",
                    relative(workspace, &project).display()
                )),
            }
        }
        inventory
            .targets
            .sort_by(|a, b| (&a.project, &a.framework).cmp(&(&b.project, &b.framework)));
        inventory.warnings.sort_unstable();
    }
    Ok(inventory)
}

async fn solution_projects(workspace: &Path, solution: &Path) -> Result<Vec<PathBuf>> {
    let output = dotnet_output(
        workspace,
        &["sln".into(), solution.as_os_str().to_owned(), "list".into()],
    )
    .await?;
    let base = solution.parent().unwrap_or(workspace);
    let mut projects = output
        .lines()
        .filter_map(|line| {
            let path = PathBuf::from(line.trim_end_matches('\r').replace('\\', "/"));
            is_project(&path).then(|| base.join(path))
        })
        .collect::<Vec<_>>();
    projects.sort_unstable();
    projects.dedup();
    Ok(projects)
}

pub(crate) async fn test_projects(workspace: &Path, selected: Option<&Path>) -> Result<Vec<PathBuf>> {
    let scopes = match selected.filter(|path| path.is_file()) {
        Some(scope) => vec![scope.to_owned()],
        None => find_scopes(workspace)?,
    };
    let mut projects = Vec::new();
    for scope in scopes {
        if is_solution(&scope) {
            projects.extend(solution_projects(workspace, &scope).await?);
        } else if is_project(&scope) {
            projects.push(scope);
        }
    }
    projects.sort_unstable();
    projects.dedup();
    Ok(projects)
}

async fn targets(
    workspace: &Path,
    project: &Path,
    configuration: Configuration,
) -> Result<(Vec<DotnetTarget>, bool)> {
    let outer = properties(workspace, project, configuration, None).await?;
    let multiple = outer["TargetFrameworks"].as_str().unwrap_or_default();
    let mut result = Vec::new();
    let mut windows_only = false;
    if multiple.is_empty() {
        if let Some(target) = executable(project, &outer, configuration, &mut windows_only) {
            result.push(target);
        }
    } else {
        for framework in multiple
            .split(';')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let scoped = properties(workspace, project, configuration, Some(framework)).await?;
            if let Some(target) = executable(project, &scoped, configuration, &mut windows_only) {
                result.push(target);
            }
        }
    }
    Ok((result, windows_only))
}

fn executable(
    project: &Path,
    props: &Value,
    configuration: Configuration,
    windows_only: &mut bool,
) -> Option<DotnetTarget> {
    let output_type = props["OutputType"].as_str()?;
    if !["Exe", "WinExe"]
        .iter()
        .any(|value| output_type.eq_ignore_ascii_case(value))
        || props["IsTestProject"]
            .as_str()
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    let framework = props["TargetFramework"].as_str()?.to_owned();
    if !cfg!(windows)
        && (framework.contains("-windows")
            || props["TargetFrameworkIdentifier"] == ".NETFramework"
            || props["UseWPF"]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case("true")))
    {
        *windows_only = true;
        return None;
    }
    if props["TargetFrameworkIdentifier"] != ".NETCoreApp" {
        return None;
    }
    let root = project.parent()?;
    let assembly = props["TargetPath"]
        .as_str()
        .filter(|path| !path.is_empty())?;
    let workdir = props["RunWorkingDirectory"]
        .as_str()
        .filter(|path| !path.is_empty());
    Some(DotnetTarget {
        project: project.to_owned(),
        framework,
        assembly: root.join(assembly),
        working_directory: workdir.map_or_else(|| root.to_owned(), |path| root.join(path)),
        configuration,
    })
}

async fn properties(
    workspace: &Path,
    project: &Path,
    configuration: Configuration,
    framework: Option<&str>,
) -> Result<Value> {
    let mut args = vec![
        "msbuild".into(), project.as_os_str().to_owned(), "-nologo".into(),
        format!("-property:Configuration={}", configuration.name()).into(),
        "-getProperty:TargetFramework,TargetFrameworks,TargetFrameworkIdentifier,TargetPath,OutputType,RunWorkingDirectory,IsTestProject,UseWPF".into(),
    ];
    if let Some(framework) = framework {
        args.push(format!("-property:TargetFramework={framework}").into());
    }
    let output = dotnet_output(workspace, &args).await?;
    let value: Value =
        serde_json::from_str(&output).context("MSBuild did not return valid project properties")?;
    Ok(value["Properties"].clone())
}

pub(crate) async fn dotnet_output(workspace: &Path, args: &[OsString]) -> Result<String> {
    let output = time::timeout(
        Duration::from_secs(60),
        Command::new("dotnet")
            .args(args)
            .current_dir(workspace)
            .env("PATH", augmented_path_os())
            .env("DOTNET_NOLOGO", "1")
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .env("DOTNET_CLI_UI_LANGUAGE", "en-US")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context(".NET SDK command timed out")?
    .context("Could not start dotnet. Install the .NET SDK and put it on PATH")?;
    ensure!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?)
}

pub(crate) fn build_arguments(
    scope: &Path,
    configuration: Configuration,
    framework: Option<&str>,
) -> Vec<OsString> {
    let mut args = vec![
        "build".into(),
        scope.as_os_str().to_owned(),
        "--configuration".into(),
        configuration.name().into(),
        "--tl:off".into(),
        "--nologo".into(),
    ];
    if let Some(framework) = framework {
        args.extend(["--framework".into(), framework.into()]);
    }
    args
}

pub(crate) fn run_arguments(target: &DotnetTarget) -> Vec<OsString> {
    vec![
        "run".into(),
        "--project".into(),
        target.project.as_os_str().to_owned(),
        "--configuration".into(),
        target.configuration.name().into(),
        "--framework".into(),
        target.framework.clone().into(),
    ]
}

pub(crate) fn test_arguments(
    workspace: &Path,
    scope: &Path,
    configuration: Configuration,
) -> Vec<OsString> {
    let mut args = vec!["test".into()];
    let testing_platform = workspace
        .ancestors()
        .map(|dir| dir.join("global.json"))
        .find(|path| path.is_file())
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|contents| serde_json::from_slice::<Value>(&contents).ok())
        .is_some_and(|file| file["test"]["runner"] == "Microsoft.Testing.Platform");
    if testing_platform {
        args.push(
            if is_solution(scope) {
                "--solution"
            } else {
                "--project"
            }
            .into(),
        );
    }
    args.extend([
        scope.as_os_str().to_owned(),
        "--configuration".into(),
        configuration.name().into(),
    ]);
    args
}

pub(crate) fn relative<'a>(workspace: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(workspace).unwrap_or(path)
}

/// The .NET app host does not find a user-local runtime through PATH alone.
pub(crate) fn configure_app_host(command: &mut Command) {
    if std::env::var_os("DOTNET_ROOT").is_some() {
        return;
    }
    let executable = if cfg!(windows) {
        "dotnet.exe"
    } else {
        "dotnet"
    };
    if let Some(path) = std::env::split_paths(&augmented_path_os())
        .filter_map(|directory| directory.join(executable).canonicalize().ok())
        .find(|path| {
            path.parent()
                .is_some_and(|root| root.join("host/fxr").is_dir())
        })
        && let Some(root) = path.parent()
    {
        command.env("DOTNET_ROOT", root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires the .NET 10 SDK"]
    async fn live_dotnet_solutions_use_the_chosen_scope_and_configuration() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let app = root.join("App With Spaces");
        let library = root.join("Library");
        std::fs::create_dir(&app)?;
        std::fs::create_dir(&library)?;
        let project = app.join("Launcher.csproj");
        std::fs::write(
            &project,
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework><OutputType>Exe</OutputType><AssemblyName>LaunchActual</AssemblyName></PropertyGroup></Project>"#,
        )?;
        std::fs::write(app.join("Program.cs"), "System.Console.WriteLine(42);\n")?;
        std::fs::write(
            library.join("Library.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
        )?;
        let solution = root.join("Selected.slnx");
        std::fs::write(
            &solution,
            r#"<Solution><Project Path="App With Spaces/Launcher.csproj" /><Project Path="Library/Library.csproj" /></Solution>"#,
        )?;
        dotnet_output(
            &root,
            &[
                "new".into(),
                "sln".into(),
                "--format".into(),
                "sln".into(),
                "-n".into(),
                "Legacy".into(),
            ],
        )
        .await?;
        dotnet_output(
            &root,
            &[
                "sln".into(),
                "Legacy.sln".into(),
                "add".into(),
                "Library/Library.csproj".into(),
            ],
        )
        .await?;

        let unselected = discover(&root, None, None, Configuration::Debug).await?;
        ensure!(unselected.selected.is_none() && unselected.scopes.len() == 2);
        let legacy = discover(
            &root,
            Some(&root.join("Legacy.sln")),
            None,
            Configuration::Debug,
        )
        .await?;
        ensure!(
            legacy.projects == vec![library.join("Library.csproj")] && legacy.targets.is_empty()
        );
        let selected = discover(&root, Some(&solution), None, Configuration::Release).await?;
        ensure!(
            selected.projects.len() == 2 && selected.targets.len() == 1,
            "{selected:?}"
        );
        let target = &selected.targets[0];
        ensure!(target.project == project && target.framework == "net10.0");
        ensure!(target.assembly == app.join("bin/Release/net10.0/LaunchActual.dll"));
        dotnet_output(
            &root,
            &build_arguments(&solution, Configuration::Release, None),
        )
        .await?;
        ensure!(target.assembly.is_file());
        let output = dotnet_output(&root, &run_arguments(target)).await?;
        ensure!(output.trim() == "42", "{output}");
        Ok(())
    }
}
