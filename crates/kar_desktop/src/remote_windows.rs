//! Send an isolated source snapshot to a Windows build host over OpenSSH.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use uuid::Uuid;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::{
    ide_project::workspace_cache,
    kar_bridge::{KarBridgeEvent, augmented_path_os},
};

const MAX_SOURCE: u64 = 768 * 1024 * 1024;
const MAX_ARCHIVE: u64 = 1024 * 1024 * 1024;
const MAX_ARTIFACT: u64 = 2 * 1024 * 1024 * 1024;
const BUILD_SCRIPT: &str = include_str!("remote_windows/build.ps1");
const BOOTSTRAP: &str = r#"
$ErrorActionPreference = 'Stop'
try {
    $reader = [IO.BinaryReader]::new([Console]::OpenStandardInput())
    $length = $reader.ReadInt32()
    if ($length -le 0 -or $length -gt 65536) { throw 'Invalid build script length.' }
    $bytes = $reader.ReadBytes($length)
    if ($bytes.Length -ne $length) { throw 'Incomplete build script.' }
    $build = [ScriptBlock]::Create([Text.Encoding]::UTF8.GetString($bytes))
    & $build $reader
    exit $LASTEXITCODE
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowsTool {
    #[default]
    Msbuild,
    Dotnet,
}

impl WindowsTool {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Msbuild => "MSBuild",
            Self::Dotnet => ".NET SDK",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowsBuildProfile {
    pub(crate) host: String,
    pub(crate) project: String,
    pub(crate) configuration: String,
    pub(crate) platform: String,
    pub(crate) tool: WindowsTool,
}

impl Default for WindowsBuildProfile {
    fn default() -> Self {
        Self {
            host: String::new(),
            project: String::new(),
            configuration: "Debug".into(),
            platform: String::new(),
            tool: WindowsTool::Msbuild,
        }
    }
}

impl WindowsBuildProfile {
    pub(crate) fn validate(&self) -> Result<PathBuf> {
        ensure!(
            !self.host.is_empty()
                && !self.host.starts_with('-')
                && self
                    .host
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b"._-@:%[]".contains(&ch)),
            "Enter a Windows SSH host or an alias from your OpenSSH configuration."
        );
        ensure!(
            valid_property(&self.configuration)
                && !self.configuration.is_empty()
                && valid_property(&self.platform),
            "Enter a configuration and optional platform containing letters, numbers, spaces, underscores, hyphens or periods."
        );
        let path = PathBuf::from(self.project.replace('\\', "/"));
        ensure!(
            relative_file(&path) && is_build_file(&path),
            "Select a workspace-relative .sln, .slnx, .csproj or .vcxproj file."
        );
        ensure!(
            self.tool != WindowsTool::Dotnet
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("vcxproj")),
            "Use Visual Studio MSBuild for a .vcxproj file."
        );
        Ok(path)
    }
}

pub(crate) fn is_build_file(path: &Path) -> bool {
    crate::dotnet_project::is_project(path)
        || crate::dotnet_project::is_solution(path)
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("vcxproj"))
}

fn valid_property(value: &str) -> bool {
    value.len() <= 128
        && value
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b" ._-".contains(&ch))
}

fn relative_file(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Job<'a> {
    id: String,
    project: &'a str,
    configuration: &'a str,
    platform: &'a str,
    tool: WindowsTool,
    archive_length: u64,
}

struct Snapshot {
    archive: tempfile::NamedTempFile,
    files: usize,
}

fn pack_sources(workspace: &Path, project: &Path) -> Result<Snapshot> {
    let root = workspace
        .canonicalize()
        .context("Could not read the local workspace")?;
    let mut archive = tempfile::NamedTempFile::new()?;
    let mut zip = ZipWriter::new(archive.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut seen = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut bytes = 0;
    let mut count = 0;
    let mut has_project = false;
    for path in workspace_files(&root)? {
        if !relative_file(&path) || !seen.insert(path.clone()) {
            continue;
        }
        let absolute = root.join(&path);
        let info = match absolute.symlink_metadata() {
            Ok(info) => info,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("Could not read {}", path.display()));
            }
        };
        if !info.is_file() || !absolute.canonicalize()?.starts_with(&root) {
            continue;
        }
        let name = archive_name(&path)?;
        ensure!(
            names.insert(name.to_lowercase()),
            "File names overlap on Windows: {name}"
        );
        ensure!(
            info.len() <= MAX_SOURCE - bytes,
            "The source snapshot exceeds 768 MiB."
        );
        let file =
            File::open(&absolute).with_context(|| format!("Could not read {}", path.display()))?;
        zip.start_file(name, options)?;
        bytes += io::copy(&mut file.take(MAX_SOURCE - bytes + 1), &mut zip)?;
        ensure!(bytes <= MAX_SOURCE, "The source snapshot exceeds 768 MiB.");
        has_project |= path == project;
        count += 1;
    }
    ensure!(
        has_project,
        "The selected project is absent from the snapshot. Check its path and Git ignore rules."
    );
    zip.finish()?;
    ensure!(
        archive.as_file().metadata()?.len() <= MAX_ARCHIVE,
        "The compressed source archive exceeds 1 GiB."
    );
    Ok(Snapshot {
        archive,
        files: count,
    })
}

fn archive_name(path: &Path) -> Result<String> {
    let mut segments = Vec::new();
    for segment in path.iter() {
        let part = segment
            .to_str()
            .context("A workspace file name is not UTF-8")?;
        ensure!(
            !part.ends_with([' ', '.'])
                && !part
                    .chars()
                    .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch)),
            "Invalid Windows file name: {}",
            path.display(),
        );
        segments.push(part);
    }
    Ok(segments.join("/"))
}

#[cfg(unix)]
fn from_git_name(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt as _;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn from_git_name(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).as_ref())
}

fn workspace_files(root: &Path) -> Result<Vec<PathBuf>> {
    if root.ancestors().any(|path| path.join(".git").exists()) {
        let list = std::process::Command::new("git")
            .current_dir(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--deduplicate",
                "--",
                ".",
            ])
            .env("PATH", augmented_path_os())
            .output()
            .context("Could not list source files using Git")?;
        ensure!(
            list.status.success(),
            "Git could not list workspace files: {}",
            String::from_utf8_lossy(&list.stderr).trim()
        );
        return Ok(list
            .stdout
            .split(|ch| *ch == 0)
            .filter(|name| !name.is_empty())
            .map(from_git_name)
            .collect());
    }

    let mut directories = vec![PathBuf::new()];
    let mut files = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(root.join(&directory))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let name = entry.file_name();
            if kind.is_file() {
                files.push(directory.join(name));
            } else if kind.is_dir()
                && !matches!(
                    name.to_str(),
                    Some(".git" | ".vs" | "bin" | "obj" | "target" | "node_modules")
                )
            {
                directories.push(directory.join(name));
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

pub(crate) async fn run(
    id: Uuid,
    workspace: &Path,
    profile: WindowsBuildProfile,
    events: &async_channel::Sender<KarBridgeEvent>,
) -> Result<i32> {
    let project = profile.validate()?;
    let project_name = archive_name(&project)?;
    let root = workspace.to_owned();
    let snapshot = tokio::task::spawn_blocking(move || pack_sources(&root, &project)).await??;
    let archive_length = snapshot.archive.as_file().metadata()?.len();
    send_log(
        events,
        id,
        format!(
            "Uploading {} files ({} KiB) to {}…\n",
            snapshot.files,
            archive_length.div_ceil(1024),
            profile.host
        ),
    )
    .await?;
    let job = Job {
        id: id.simple().to_string(),
        project: &project_name,
        configuration: &profile.configuration,
        platform: &profile.platform,
        tool: profile.tool,
        archive_length,
    };
    let header = serde_json::to_vec(&job)?;
    let remote = format!(
        "powershell -NoLogo -NoProfile -NonInteractive -EncodedCommand {}",
        BASE64.encode(
            BOOTSTRAP
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        )
    );
    let mut child = Command::new("ssh")
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
        ])
        .arg(&profile.host)
        .arg(remote)
        .current_dir(workspace)
        .env("PATH", augmented_path_os())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Could not start OpenSSH")?;
    let mut input = child.stdin.take().context("Missing SSH stdin")?;
    let stdout = child.stdout.take().context("Missing SSH stdout")?;
    let stderr = child.stderr.take().context("Missing SSH stderr")?;
    let prefix = format!("\u{1e}KworkBuild {} ", job.id);
    let upload = async {
        let result = async {
            write_header(&mut input, BUILD_SCRIPT.as_bytes()).await?;
            write_header(&mut input, &header).await?;
            let mut archive = tokio::fs::File::open(snapshot.archive.path()).await?;
            tokio::io::copy(&mut archive, &mut input).await?;
            input.shutdown().await
        }
        .await;
        drop(input);
        // Keep draining diagnostics when authentication or the server rejects the input.
        Ok::<_, anyhow::Error>(result)
    };
    let stderr = async {
        let mut reader = BufReader::new(stderr);
        let mut buffer = Vec::new();
        while reader.read_until(b'\n', &mut buffer).await? != 0 {
            send_log(events, id, String::from_utf8_lossy(&buffer).into_owned()).await?;
            buffer.clear();
        }
        Ok::<_, anyhow::Error>(())
    };
    let (upload, download, (), status) = tokio::try_join!(
        upload,
        read_build_output(stdout, workspace, &prefix, events, id),
        stderr,
        async {
            child
                .wait()
                .await
                .context("Could not wait for the SSH build")
        },
    )?;
    if !status.success() {
        return Ok(status.code().unwrap_or(1));
    }
    upload.context("The workspace snapshot upload did not finish")?;
    ensure!(
        download.finished == Some(0) && download.mapped,
        "The Windows host did not confirm completion."
    );
    if let Some(archive) = download.archive {
        ensure!(
            archive.length == archive.expected,
            "The artifact download was incomplete."
        );
        ZipArchive::new(archive.file.reopen()?)
            .context("Windows returned a damaged artifact archive")?;
        let filename = format!(
            "{}-{}.zip",
            project_name
                .rsplit('/')
                .next()
                .unwrap_or("windows-build")
                .replace('.', "-"),
            job.id
        );
        let path = archive.directory.join(filename);
        archive.file.persist_noclobber(&path)?;
        events
            .send(KarBridgeEvent::WindowsBuildArtifact { id, path })
            .await?;
    }
    Ok(0)
}

async fn write_header(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    value: &[u8],
) -> io::Result<()> {
    writer.write_u32_le(value.len() as u32).await?;
    writer.write_all(value).await
}

async fn send_log(
    events: &async_channel::Sender<KarBridgeEvent>,
    id: Uuid,
    chunk: String,
) -> Result<()> {
    events
        .send(KarBridgeEvent::TerminalOutputChunk { id, chunk })
        .await?;
    Ok(())
}

#[derive(Default)]
struct Download {
    archive: Option<Artifact>,
    finished: Option<i32>,
    mapped: bool,
}

struct Artifact {
    file: tempfile::NamedTempFile,
    directory: PathBuf,
    expected: u64,
    length: u64,
}

async fn read_build_output(
    stdout: tokio::process::ChildStdout,
    workspace: &Path,
    prefix: &str,
    events: &async_channel::Sender<KarBridgeEvent>,
    id: Uuid,
) -> Result<Download> {
    let mut reader = BufReader::new(stdout);
    let mut buffer = Vec::new();
    let mut result = Download::default();
    while reader.read_until(b'\n', &mut buffer).await? != 0 {
        let line = String::from_utf8_lossy(&buffer);
        if let Some(record) = line.strip_prefix(prefix) {
            let (kind, value) = record
                .trim_end_matches(['\r', '\n'])
                .split_once(' ')
                .context("Invalid Windows build reply")?;
            ensure!(
                result.finished.is_none(),
                "Unexpected reply after the Windows build finished."
            );
            match kind {
                "root" if !result.mapped && windows_absolute(value) => {
                    events
                        .send(KarBridgeEvent::WindowsBuildSource {
                            id,
                            root: value.to_owned(),
                        })
                        .await?;
                    result.mapped = true;
                }
                "archive" if result.mapped && result.archive.is_none() => {
                    let bytes: u64 = value.parse().context("Invalid Windows artifact size")?;
                    ensure!(
                        (1..=MAX_ARTIFACT).contains(&bytes),
                        "The Windows artifact is empty or exceeds 2 GiB."
                    );
                    let directory = workspace_cache(workspace, "windows-build");
                    fs::create_dir_all(&directory)?;
                    let file = tempfile::NamedTempFile::new_in(&directory)?;
                    result.archive = Some(Artifact {
                        file,
                        directory,
                        expected: bytes,
                        length: 0,
                    });
                    send_log(
                        events,
                        id,
                        "Downloading Windows build artifacts…\n".to_owned(),
                    )
                    .await?;
                }
                "data" if result.archive.is_some() => {
                    let data = BASE64.decode(value)?;
                    let archive = result
                        .archive
                        .as_mut()
                        .context("Unexpected artifact data")?;
                    archive.length += data.len() as u64;
                    ensure!(
                        archive.length <= archive.expected,
                        "The Windows artifact exceeded its declared size."
                    );
                    archive.file.write_all(&data)?;
                }
                "finished" if result.mapped => result.finished = Some(value.parse()?),
                _ => bail!("Unexpected Windows build reply: {kind}"),
            }
        } else {
            send_log(events, id, line.into_owned()).await?;
        }
        buffer.clear();
    }
    Ok(result)
}

fn windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
        && matches!(bytes.get(2), Some(b'/' | b'\\'))
        || path.starts_with(r"\\")
        || path.starts_with("//")
}

pub(crate) fn local_source_path(root: &str, file: &str, project: Option<&str>) -> Option<PathBuf> {
    let root = root.replace('\\', "/");
    let root = root.trim_end_matches('/');
    let file = file.replace('\\', "/");
    let relative = |path: &str| {
        let prefix = path.get(..root.len())?;
        let suffix = path.get(root.len()..)?;
        let candidate = PathBuf::from(suffix.strip_prefix('/')?);
        (prefix.eq_ignore_ascii_case(root)
            && relative_file(&candidate)
            && !candidate.to_str()?.contains(':'))
        .then_some(candidate)
    };
    if windows_absolute(&file) {
        return relative(&file);
    }
    let filename = Path::new(&file);
    if !relative_file(filename) || file.contains(':') {
        return None;
    }
    match project {
        Some(project) => {
            let project = project.replace('\\', "/");
            let project = if windows_absolute(&project) {
                relative(&project)?
            } else {
                PathBuf::from(project)
            };
            let resolved = project.parent()?.join(filename);
            (relative_file(&resolved) && !resolved.to_str()?.contains(':')).then_some(resolved)
        }
        None => Some(filename.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_only_diagnostics_inside_the_windows_snapshot() {
        let root = r"C:\Users\Test\TEMP\kwrok-build\workspace";
        assert_eq!(
            local_source_path(
                root,
                r"c:\users\test\temp\kwrok-build\Workspace\App\main.cpp",
                None
            ),
            Some("App/main.cpp".into()),
        );
        assert_eq!(
            local_source_path(
                root,
                r"Program.cs",
                Some(r"C:\Users\Test\TEMP\kwrok-build\workspace\App\App.csproj")
            ),
            Some("App/Program.cs".into()),
        );
        assert_eq!(
            local_source_path(
                root,
                r"C:\Users\Test\TEMP\kwrok-build\Workspace-old\bad.cpp",
                None
            ),
            None
        );
        assert_eq!(
            local_source_path(
                root,
                r"C:\Users\Test\TEMP\kwrok-build\Workspace\..\bad.cpp",
                None
            ),
            None
        );
    }

    #[test]
    fn snapshot_uses_saved_source_and_excludes_ignored_files_and_links() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        ensure!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()?
                .success()
        );
        fs::write(root.join(".gitignore"), "ignored.bin\n")?;
        fs::write(root.join("ignored.bin"), "ignored")?;
        fs::write(root.join("Example.csproj"), "project")?;
        fs::write(root.join("Program.cs"), "saved text")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", root.join("outside.cs"))?;

        let snapshot = pack_sources(root, Path::new("Example.csproj"))?;
        let mut archive = ZipArchive::new(snapshot.archive.reopen()?)?;
        let names = archive
            .file_names()
            .map(|name| name.map(std::borrow::Cow::into_owned))
            .collect::<Result<BTreeSet<_>, _>>()?;
        assert_eq!(
            names,
            BTreeSet::from([
                ".gitignore".into(),
                "Example.csproj".into(),
                "Program.cs".into()
            ])
        );
        let mut program = String::new();
        archive
            .by_name("Program.cs")?
            .read_to_string(&mut program)?;
        assert_eq!(program, "saved text");
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the configured and trusted ROYLIN Windows SSH host with MSVC"]
    async fn live_roylin_reports_msvc_diagnostics_and_returns_pe_artifacts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let project = "C++ Probe.vcxproj";
        fs::write(root.join(project), VCXPROJ)?;
        let program = root.join("main.cpp");
        fs::write(&program, "int main() { return missing_value; }\n")?;
        let profile = WindowsBuildProfile {
            host: "roylin".into(),
            project: project.into(),
            configuration: "Release".into(),
            platform: "x64".into(),
            tool: WindowsTool::Msbuild,
        };
        let (code, root_on_windows, _, output) = build_for_test(&root, profile.clone()).await?;
        ensure!(code != 0 && output.contains("C2065"), "{output}");
        let remote = root_on_windows.context("Missing remote error location mapping")?;
        let line = output
            .lines()
            .find(|line| line.contains("C2065"))
            .context("Missing C2065")?;
        let (file, _) = line
            .trim()
            .split_once('(')
            .context("Missing MSVC source file")?;
        ensure!(
            local_source_path(&remote, file, None) == Some("main.cpp".into()),
            "{line}"
        );

        fs::write(
            program,
            "#include <cstdio>\nint main() { std::puts(\"win build\"); return 0; }\n",
        )?;
        let (code, _, archive, output) = build_for_test(&root, profile).await?;
        ensure!(code == 0, "{output}");
        assert_pe(
            archive.context("Missing MSBuild artifacts")?,
            "WinProbe.exe",
        )?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires the configured and trusted ROYLIN Windows SSH host with the .NET 10 SDK"]
    async fn live_roylin_builds_sdk_wpf_and_downloads_its_artifacts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        fs::write(
            root.join("WpfProbe.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>WinExe</OutputType><TargetFramework>net10.0-windows</TargetFramework><UseWPF>true</UseWPF></PropertyGroup></Project>"#,
        )?;
        fs::write(
            root.join("App.xaml"),
            r#"<Application x:Class="WpfProbe.App" xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" StartupUri="MainWindow.xaml" />"#,
        )?;
        fs::write(
            root.join("App.xaml.cs"),
            "namespace WpfProbe; public partial class App : System.Windows.Application { }\n",
        )?;
        fs::write(
            root.join("MainWindow.xaml"),
            r#"<Window x:Class="WpfProbe.MainWindow" xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" Title="WPF build probe" Height="240" Width="420"><Grid><TextBlock Text="Windows build" /></Grid></Window>"#,
        )?;
        fs::write(
            root.join("MainWindow.xaml.cs"),
            "namespace WpfProbe; public partial class MainWindow : System.Windows.Window { public MainWindow() { InitializeComponent(); } }\n",
        )?;
        let profile = WindowsBuildProfile {
            host: "roylin".into(),
            project: "WpfProbe.csproj".into(),
            tool: WindowsTool::Dotnet,
            ..WindowsBuildProfile::default()
        };
        let (code, _, archive, output) = build_for_test(&root, profile).await?;
        ensure!(code == 0, "{output}");
        assert_pe(
            archive.context("Missing WPF build artifacts")?,
            "WpfProbe.exe",
        )?;
        Ok(())
    }

    async fn build_for_test(
        root: &Path,
        profile: WindowsBuildProfile,
    ) -> Result<(i32, Option<String>, Option<PathBuf>, String)> {
        let (events, incoming) = async_channel::unbounded();
        let result = run(Uuid::new_v4(), root, profile, &events).await;
        let mut log = String::new();
        let mut remote_root = None;
        let mut archive = None;
        while let Ok(event) = incoming.try_recv() {
            match event {
                KarBridgeEvent::TerminalOutputChunk { chunk, .. } => log.push_str(&chunk),
                KarBridgeEvent::WindowsBuildSource { root, .. } => remote_root = Some(root),
                KarBridgeEvent::WindowsBuildArtifact { path, .. } => archive = Some(path),
                _ => {}
            }
        }
        let code = result.with_context(|| log.clone())?;
        Ok((code, remote_root, archive, log))
    }

    fn assert_pe(path: PathBuf, filename: &str) -> Result<()> {
        let mut zip = ZipArchive::new(File::open(&path)?)?;
        let name = zip
            .file_names()
            .filter_map(Result::ok)
            .find(|name| name.rsplit(['/', '\\']).next() == Some(filename))
            .context("Executable absent from build artifacts")?
            .into_owned();
        let mut signature = [0u8; 2];
        zip.by_name(&name)?.read_exact(&mut signature)?;
        assert_eq!(&signature, b"MZ");
        drop(zip);
        fs::remove_file(path)?;
        Ok(())
    }

    const VCXPROJ: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Project DefaultTargets="Build" xmlns="http://schemas.microsoft.com/developer/msbuild/2003">
  <ItemGroup Label="ProjectConfigurations">
    <ProjectConfiguration Include="Release|x64"><Configuration>Release</Configuration><Platform>x64</Platform></ProjectConfiguration>
  </ItemGroup>
  <PropertyGroup Label="Globals">
    <VCProjectVersion>17.0</VCProjectVersion>
    <ProjectGuid>{B6DEC783-A01D-4B1D-AE93-BE53BBD1A432}</ProjectGuid>
    <WindowsTargetPlatformVersion>10.0</WindowsTargetPlatformVersion>
  </PropertyGroup>
  <Import Project="$(VCTargetsPath)\Microsoft.Cpp.Default.props" />
  <PropertyGroup Label="Configuration"><ConfigurationType>Application</ConfigurationType><PlatformToolset>v143</PlatformToolset></PropertyGroup>
  <Import Project="$(VCTargetsPath)\Microsoft.Cpp.props" />
  <PropertyGroup><TargetName>WinProbe</TargetName></PropertyGroup>
  <ItemDefinitionGroup><Link><SubSystem>Console</SubSystem></Link></ItemDefinitionGroup>
  <ItemGroup><ClCompile Include="main.cpp" /></ItemGroup>
  <Import Project="$(VCTargetsPath)\Microsoft.Cpp.targets" />
</Project>"#;
}
