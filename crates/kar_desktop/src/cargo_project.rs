//! Executable targets reported by Cargo for the selected workspace.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::kar_bridge::augmented_path_os;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CargoTarget {
    pub(crate) package_id: String,
    pub(crate) package: String,
    pub(crate) name: String,
    pub(crate) source: PathBuf,
    pub(crate) package_dir: PathBuf,
    pub(crate) example: bool,
    pub(crate) default_run: bool,
}

impl CargoTarget {
    pub(crate) fn arguments(&self) -> [String; 4] {
        [
            "--package".into(),
            self.package.clone(),
            if self.example { "--example" } else { "--bin" }.into(),
            self.name.clone(),
        ]
    }

    pub(crate) fn label(&self) -> String {
        if self.example {
            format!("{} · {} (example)", self.package, self.name)
        } else {
            format!("{} · {}", self.package, self.name)
        }
    }
}

#[derive(Deserialize)]
struct Metadata {
    workspace_members: Vec<String>,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: PathBuf,
    default_run: Option<String>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    crate_types: Vec<String>,
    src_path: PathBuf,
}

pub(crate) async fn targets(workspace: &Path) -> Result<Vec<CargoTarget>> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio::process::Command::new("cargo")
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .current_dir(workspace)
            .env("PATH", augmented_path_os())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Cargo metadata timed out")?
    .context("Could not launch Cargo")?;
    ensure!(
        output.status.success(),
        "Cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let metadata: Metadata =
        serde_json::from_slice(&output.stdout).context("Invalid Cargo metadata")?;
    let mut targets = Vec::new();
    for package in metadata.packages {
        if !metadata.workspace_members.contains(&package.id) {
            continue;
        }
        let Some(package_dir) = package.manifest_path.parent() else {
            continue;
        };
        for target in package.targets {
            let example = target.kind.iter().any(|kind| kind == "example");
            if !target.crate_types.iter().any(|kind| kind == "bin")
                || (!example && !target.kind.iter().any(|kind| kind == "bin"))
            {
                continue;
            }
            targets.push(CargoTarget {
                package_id: package.id.clone(),
                package: package.name.clone(),
                default_run: !example && package.default_run.as_ref() == Some(&target.name),
                name: target.name,
                source: target.src_path,
                package_dir: package_dir.to_owned(),
                example,
            });
        }
    }
    targets.sort_by(|a, b| (&a.package, a.example, &a.name).cmp(&(&b.package, b.example, &b.name)));
    Ok(targets)
}

pub(crate) fn preferred_target(targets: &[CargoTarget], source: Option<&Path>) -> Option<usize> {
    if targets.len() == 1 {
        return Some(0);
    }
    let source = source?;
    if let Some(index) = targets.iter().position(|target| target.source == source) {
        return Some(index);
    }
    let package = targets
        .iter()
        .filter(|target| source.starts_with(&target.package_dir))
        .max_by_key(|target| target.package_dir.components().count())?;
    let mut bins = targets
        .iter()
        .enumerate()
        .filter(|(_, target)| target.package_id == package.package_id && !target.example);
    let first = bins.next()?;
    if first.1.default_run {
        Some(first.0)
    } else if let Some(second) = bins.next() {
        std::iter::once(second)
            .chain(bins)
            .find_map(|(index, target)| target.default_run.then_some(index))
    } else {
        Some(first.0)
    }
}
