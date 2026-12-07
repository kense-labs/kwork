//! Visual Studio-style Project Properties & Dependency inspection for Cargo, .NET, CMake, and K,
//! plus portable `.vscode/launch.json` and `.NET launchSettings.json` import/export.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::launch_profiles::LaunchOptions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectKind {
    Cargo,
    Dotnet,
    Cmake,
    Klang,
    Unknown,
}

impl ProjectKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cargo => "Rust / Cargo",
            Self::Dotnet => ".NET / C#",
            Self::Cmake => "C / C++ (CMake)",
            Self::Klang => "K Language",
            Self::Unknown => "Folder Workspace",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyEntry {
    pub name: String,
    pub version: String,
    /// `"runtime"` | `"dev"` | `"build"` | `"project"` | `"cmake"`
    pub section: String,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectPropertiesSnapshot {
    pub kind: Option<ProjectKind>,
    pub manifest_path: Option<PathBuf>,
    pub name: String,
    pub version: String,
    pub edition_or_tfm: String,
    pub output_type: String,
    pub properties: Vec<(String, String)>,
    pub features: Vec<String>,
    pub dependencies: Vec<DependencyEntry>,
    pub workspace_members: Vec<String>,
}

impl ProjectPropertiesSnapshot {
    pub fn inspect(workspace: &Path) -> Self {
        let cargo_toml = workspace.join("Cargo.toml");
        if cargo_toml.is_file() {
            return inspect_cargo(workspace, &cargo_toml);
        }
        if let Some(csproj) = find_first_with_ext(workspace, "csproj", 2) {
            return inspect_dotnet(workspace, &csproj);
        }
        let cmake = workspace.join("CMakeLists.txt");
        if cmake.is_file() {
            return inspect_cmake(workspace, &cmake);
        }
        if let Some(entry) = crate::ide_project::default_k_entry(workspace) {
            return ProjectPropertiesSnapshot {
                kind: Some(ProjectKind::Klang),
                manifest_path: Some(workspace.join(&entry)),
                name: workspace
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "K Project".into()),
                version: "0.1.0".into(),
                edition_or_tfm: "K Toolchain".into(),
                output_type: "Native / Bytecode".into(),
                properties: vec![("Entry File".into(), entry.display().to_string())],
                ..Default::default()
            };
        }
        ProjectPropertiesSnapshot {
            kind: Some(ProjectKind::Unknown),
            name: workspace
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Workspace".into()),
            ..Default::default()
        }
    }
}

fn inspect_cargo(workspace: &Path, manifest: &Path) -> ProjectPropertiesSnapshot {
    let mut snap = ProjectPropertiesSnapshot {
        kind: Some(ProjectKind::Cargo),
        manifest_path: Some(manifest.to_path_buf()),
        name: workspace
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Cargo".into()),
        output_type: "Cargo Crate".into(),
        ..Default::default()
    };
    let Ok(raw) = std::fs::read_to_string(manifest) else {
        return snap;
    };
    let Ok(doc) = raw.parse::<toml::Table>() else {
        return snap;
    };

    if let Some(pkg) = doc.get("package").and_then(|v| v.as_table()) {
        if let Some(n) = pkg.get("name").and_then(|v| v.as_str()) {
            snap.name = n.to_string();
        }
        if let Some(v) = pkg.get("version").and_then(|v| v.as_str()) {
            snap.version = v.to_string();
        }
        if let Some(ed) = pkg.get("edition").and_then(|v| v.as_str()) {
            snap.edition_or_tfm = format!("Edition {ed}");
        }
        if let Some(msrv) = pkg.get("rust-version").and_then(|v| v.as_str()) {
            snap.properties.push(("MSRV".into(), msrv.to_string()));
        }
        if let Some(lic) = pkg.get("license").and_then(|v| v.as_str()) {
            snap.properties.push(("License".into(), lic.to_string()));
        }
    } else if let Some(ws) = doc.get("workspace").and_then(|v| v.as_table()) {
        snap.output_type = "Cargo Workspace".into();
        if let Some(ws_pkg) = ws.get("package").and_then(|v| v.as_table()) {
            if let Some(v) = ws_pkg.get("version").and_then(|v| v.as_str()) {
                snap.version = v.to_string();
            }
            if let Some(ed) = ws_pkg.get("edition").and_then(|v| v.as_str()) {
                snap.edition_or_tfm = format!("Edition {ed}");
            }
        }
        if let Some(members) = ws.get("members").and_then(|v| v.as_array()) {
            snap.workspace_members = members
                .iter()
                .filter_map(|m| m.as_str().map(str::to_string))
                .collect();
            snap.properties.push((
                "Members".into(),
                format!("{} workspace patterns", snap.workspace_members.len()),
            ));
        }
        if let Some(ws_deps) = ws.get("dependencies").and_then(|v| v.as_table()) {
            collect_toml_deps(ws_deps, "workspace", &mut snap.dependencies);
        }
    }

    if let Some(feats) = doc.get("features").and_then(|v| v.as_table()) {
        snap.features = feats.keys().cloned().collect();
    }
    for (table_key, section) in [
        ("dependencies", "runtime"),
        ("dev-dependencies", "dev"),
        ("build-dependencies", "build"),
    ] {
        if let Some(tbl) = doc.get(table_key).and_then(|v| v.as_table()) {
            collect_toml_deps(tbl, section, &mut snap.dependencies);
        }
    }
    if let Some(profiles) = doc.get("profile").and_then(|v| v.as_table()) {
        let names: Vec<String> = profiles.keys().cloned().collect();
        if !names.is_empty() {
            snap.properties
                .push(("Profiles".into(), names.join(", ")));
        }
    }
    snap
}

fn collect_toml_deps(tbl: &toml::Table, section: &str, out: &mut Vec<DependencyEntry>) {
    for (name, val) in tbl {
        let (version, features) = match val {
            toml::Value::String(v) => (v.clone(), Vec::new()),
            toml::Value::Table(t) => {
                let v = t
                    .get("version")
                    .and_then(|x| x.as_str())
                    .map(str::to_string)
                    .or_else(|| {
                        t.get("path")
                            .and_then(|x| x.as_str())
                            .map(|p| format!("path:{p}"))
                    })
                    .or_else(|| {
                        t.get("git")
                            .and_then(|x| x.as_str())
                            .map(|g| format!("git:{g}"))
                    })
                    .or_else(|| {
                        t.get("workspace")
                            .and_then(|x| x.as_bool())
                            .filter(|&b| b)
                            .map(|_| "workspace".to_string())
                    })
                    .unwrap_or_else(|| "*".into());
                let feats = t
                    .get("features")
                    .and_then(|f| f.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                (v, feats)
            }
            _ => ("*".into(), Vec::new()),
        };
        out.push(DependencyEntry {
            name: name.clone(),
            version,
            section: section.to_string(),
            features,
        });
    }
}

fn inspect_dotnet(_workspace: &Path, csproj: &Path) -> ProjectPropertiesSnapshot {
    let mut snap = ProjectPropertiesSnapshot {
        kind: Some(ProjectKind::Dotnet),
        manifest_path: Some(csproj.to_path_buf()),
        name: csproj
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| ".NET Project".into()),
        output_type: "Library".into(),
        ..Default::default()
    };
    let Ok(raw) = std::fs::read_to_string(csproj) else {
        return snap;
    };
    let Ok(doc) = roxmltree::Document::parse(&raw) else {
        return snap;
    };
    if let Some(sdk) = doc.root_element().attribute("Sdk") {
        snap.properties.push(("SDK".into(), sdk.to_string()));
    }
    for node in doc.descendants() {
        let tag = node.tag_name().name();
        let text = node.text().map(str::trim).unwrap_or("");
        match tag {
            "TargetFramework" | "TargetFrameworks" if !text.is_empty() => {
                snap.edition_or_tfm = text.to_string();
            }
            "OutputType" if !text.is_empty() => {
                snap.output_type = text.to_string();
            }
            "Version" | "AssemblyVersion" if !text.is_empty() && snap.version.is_empty() => {
                snap.version = text.to_string();
            }
            "Nullable" | "ImplicitUsings" | "LangVersion" | "AssemblyName" | "RootNamespace"
                if !text.is_empty() =>
            {
                snap.properties.push((tag.to_string(), text.to_string()));
            }
            "PackageReference" => {
                if let Some(pkg) = node.attribute("Include").or_else(|| node.attribute("Update")) {
                    let ver = node
                        .attribute("Version")
                        .unwrap_or("*")
                        .to_string();
                    snap.dependencies.push(DependencyEntry {
                        name: pkg.to_string(),
                        version: ver,
                        section: "nuget".into(),
                        features: Vec::new(),
                    });
                }
            }
            "ProjectReference" => {
                if let Some(inc) = node.attribute("Include") {
                    snap.dependencies.push(DependencyEntry {
                        name: inc.to_string(),
                        version: "project".into(),
                        section: "project".into(),
                        features: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
    snap
}

fn inspect_cmake(workspace: &Path, cmake: &Path) -> ProjectPropertiesSnapshot {
    let mut snap = ProjectPropertiesSnapshot {
        kind: Some(ProjectKind::Cmake),
        manifest_path: Some(cmake.to_path_buf()),
        name: workspace
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "CMake".into()),
        output_type: "CMake Project".into(),
        ..Default::default()
    };
    if let Ok(raw) = std::fs::read_to_string(cmake) {
        for line in raw.lines() {
            let t = line.trim();
            let low = t.to_ascii_lowercase();
            if low.starts_with("project(")
                && let Some(inner) = t.split('(').nth(1).and_then(|s| s.split(')').next())
                && let Some(name) = inner.split_whitespace().next()
            {
                snap.name = name.trim_matches('"').to_string();
            } else if low.starts_with("find_package(")
                && let Some(inner) = t.split('(').nth(1).and_then(|s| s.split(')').next())
                && let Some(pkg) = inner.split_whitespace().next()
            {
                let ver = inner
                    .split_whitespace()
                    .nth(1)
                    .filter(|s| s.chars().next().is_some_and(|c| c.is_ascii_digit()))
                    .unwrap_or("*")
                    .to_string();
                snap.dependencies.push(DependencyEntry {
                    name: pkg.to_string(),
                    version: ver,
                    section: "cmake".into(),
                    features: Vec::new(),
                });
            } else if low.contains("cmake_cxx_standard") {
                for tok in t.split_whitespace() {
                    let clean = tok.trim_matches(|c: char| !c.is_ascii_digit());
                    if matches!(clean, "11" | "14" | "17" | "20" | "23" | "26") {
                        snap.edition_or_tfm = format!("C++{clean}");
                    }
                }
            }
        }
    }
    if workspace.join("CMakePresets.json").is_file() {
        snap.properties
            .push(("Presets".into(), "CMakePresets.json detected".into()));
    }
    snap
}

fn find_first_with_ext(root: &Path, ext: &str, max_depth: usize) -> Option<PathBuf> {
    fn visit(dir: &Path, ext: &str, depth: usize, max_depth: usize) -> Option<PathBuf> {
        let entries = std::fs::read_dir(dir).ok()?;
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                return Some(p);
            } else if p.is_dir() && depth < max_depth {
                let name = entry.file_name();
                if !matches!(name.to_str(), Some(".git" | "target" | "bin" | "obj" | "node_modules")) {
                    subdirs.push(p);
                }
            }
        }
        for sub in subdirs {
            if let Some(found) = visit(&sub, ext, depth + 1, max_depth) {
                return Some(found);
            }
        }
        None
    }
    visit(root, ext, 0, max_depth)
}

/// Import portable launch profiles from `.vscode/launch.json` or `.NET Properties/launchSettings.json`.
pub(crate) fn import_portable_launch_profiles(workspace: &Path) -> Vec<(String, LaunchOptions)> {
    let mut imported = Vec::new();
    let vscode_launch = workspace.join(".vscode").join("launch.json");
    if let Ok(raw) = std::fs::read_to_string(&vscode_launch)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(configs) = val["configurations"].as_array()
    {
        for cfg in configs {
            let name = cfg["name"]
                .as_str()
                .unwrap_or("Imported Launch")
                .to_string();
            let args: Vec<String> = cfg["args"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let cwd = cfg["cwd"]
                .as_str()
                .map(|s| s.replace("${workspaceFolder}", "."))
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let mut env = BTreeMap::new();
            if let Some(obj) = cfg["env"].as_object() {
                for (k, v) in obj {
                    if let Some(val_str) = v.as_str() {
                        env.insert(k.clone(), val_str.to_string());
                    }
                }
            }
            imported.push((name, LaunchOptions { args, cwd, env }));
        }
    }

    let dotnet_launch = workspace.join("Properties").join("launchSettings.json");
    if let Ok(raw) = std::fs::read_to_string(&dotnet_launch)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(profiles) = val["profiles"].as_object()
    {
        for (name, cfg) in profiles {
            let args = cfg["commandLineArgs"]
                .as_str()
                .and_then(|s| shell_words::split(s).ok())
                .unwrap_or_default();
            let cwd = cfg["workingDirectory"].as_str().map(PathBuf::from);
            let mut env = BTreeMap::new();
            if let Some(obj) = cfg["environmentVariables"].as_object() {
                for (k, v) in obj {
                    if let Some(val_str) = v.as_str() {
                        env.insert(k.clone(), val_str.to_string());
                    }
                }
            }
            imported.push((name.clone(), LaunchOptions { args, cwd, env }));
        }
    }
    imported
}

/// Export launch profiles to workspace-portable `.vscode/launch.json`.
pub(crate) fn export_vscode_launch_json(
    workspace: &Path,
    profiles: &[(String, LaunchOptions)],
) -> anyhow::Result<PathBuf> {
    let dir = workspace.join(".vscode");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("launch.json");
    let configs: Vec<Value> = profiles
        .iter()
        .map(|(name, opt)| {
            let cwd_str = opt
                .cwd
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "${workspaceFolder}".to_string());
            json!({
                "name": name,
                "type": "lldb",
                "request": "launch",
                "cwd": cwd_str,
                "args": opt.args,
                "env": opt.env,
            })
        })
        .collect();
    let payload = json!({
        "version": "0.2.0",
        "configurations": configs,
    });
    std::fs::write(&path, serde_json::to_string_pretty(&payload)?)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_cargo_toml_and_roundtrips_vscode_launch_json() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            r#"
[package]
name = "demo-app"
version = "0.4.2"
edition = "2024"

[features]
default = ["fast"]
fast = []

[dependencies]
serde = { version = "1.0", features = ["derive"] }

[dev-dependencies]
tempfile = "3"
"#,
        )
        .unwrap();
        let snap = ProjectPropertiesSnapshot::inspect(dir.path());
        assert_eq!(snap.kind, Some(ProjectKind::Cargo));
        assert_eq!(snap.name, "demo-app");
        assert_eq!(snap.version, "0.4.2");
        assert!(snap.dependencies.iter().any(|d| d.name == "serde" && d.section == "runtime"));
        assert!(snap.dependencies.iter().any(|d| d.name == "tempfile" && d.section == "dev"));

        let mut env = BTreeMap::new();
        env.insert("RUST_LOG".into(), "debug".into());
        export_vscode_launch_json(
            dir.path(),
            &[(
                "Debug Demo".into(),
                LaunchOptions {
                    args: vec!["--port".into(), "8080".into()],
                    cwd: None,
                    env,
                },
            )],
        )
        .unwrap();
        let loaded = import_portable_launch_profiles(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].0, "Debug Demo");
        assert_eq!(loaded[0].1.args, vec!["--port", "8080"]);
    }
}
