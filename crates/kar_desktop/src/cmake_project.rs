//! Configure CMake out of tree and read its File API codemodel.

use std::{
    ffi::OsString,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use crate::kar_bridge::augmented_path_os;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmakeTarget {
    pub(crate) name: String,
    pub(crate) program: PathBuf,
    pub(crate) sources: Vec<PathBuf>,
}

pub(crate) fn build_directory(workspace: &Path) -> PathBuf {
    let mut digest = DefaultHasher::new();
    workspace.hash(&mut digest);
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::home_dir().map(|home| {
                if cfg!(target_os = "macos") {
                    home.join("Library/Caches")
                } else {
                    home.join(".cache")
                }
            })
        })
        .unwrap_or_else(std::env::temp_dir);
    cache
        .join("Kwork/cmake")
        .join(format!("{:016x}", digest.finish()))
}

pub(crate) fn build_arguments(build: &Path, target: Option<&str>) -> Vec<OsString> {
    let mut args = vec!["--build".into(), build.as_os_str().to_owned()];
    if let Some(target) = target {
        args.extend(["--target".into(), target.into()]);
    }
    args
}

pub(crate) async fn configure(workspace: &Path, build: &Path) -> Result<Vec<CmakeTarget>> {
    ensure!(
        workspace.join("CMakeLists.txt").is_file(),
        "No CMakeLists.txt in this workspace"
    );
    let api = build.join(".cmake/api/v1");
    let query = api.join("query/client-kwrok");
    std::fs::create_dir_all(&query)
        .context("Could not create the CMake File API query directory")?;
    std::fs::write(query.join("codemodel-v2"), [])
        .context("Could not write the CMake File API query")?;
    let result = tokio::time::timeout(
        Duration::from_secs(120),
        tokio::process::Command::new("cmake")
            .arg("-S")
            .arg(workspace)
            .arg("-B")
            .arg(build)
            .args([
                "-G",
                "Unix Makefiles",
                "-DCMAKE_BUILD_TYPE=Debug",
                "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
                "-DCMAKE_COLOR_DIAGNOSTICS=OFF",
            ])
            .current_dir(workspace)
            .env("PATH", augmented_path_os())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("CMake configure timed out")?
    .context("Could not launch CMake. Install cmake and make, then try again.")?;
    ensure!(
        result.status.success(),
        "CMake configure failed:\n{}\n{}",
        String::from_utf8_lossy(&result.stdout).trim(),
        String::from_utf8_lossy(&result.stderr).trim()
    );
    let reply = api.join("reply");
    let index = std::fs::read_dir(&reply)?
        .filter_map(Result::ok)
        .filter_map(|file| file.file_name().into_string().ok())
        .filter(|name| name.starts_with("index-") && name.ends_with(".json"))
        .max()
        .context("CMake did not write a File API index")?;
    let index = read_reply(&reply, Some(&index))?;
    let model = read_reply(
        &reply,
        index["reply"]["client-kwrok"]["codemodel-v2"]["jsonFile"].as_str(),
    )?;
    let targets = model["configurations"][0]["targets"]
        .as_array()
        .context("CMake omitted the Debug codemodel")?;
    let mut executables = Vec::new();
    for entry in targets {
        let target = read_reply(&reply, entry["jsonFile"].as_str())?;
        if target["type"] != "EXECUTABLE" {
            continue;
        }
        let name = target["name"]
            .as_str()
            .context("CMake omitted the target name")?;
        let Some(program) = target["artifacts"][0]["path"].as_str() else {
            continue;
        };
        let sources = target["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|source| source["path"].as_str().map(|path| workspace.join(path)))
            .collect();
        executables.push(CmakeTarget {
            name: name.into(),
            program: build.join(program),
            sources,
        });
    }
    executables.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(executables)
}

fn read_reply(directory: &Path, name: Option<&str>) -> Result<Value> {
    let name = Path::new(name.context("CMake omitted a File API reply name")?);
    let mut parts = name.components();
    ensure!(
        matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none(),
        "Invalid CMake reply name"
    );
    let path = directory.join(name);
    let contents =
        std::fs::read(&path).with_context(|| format!("Could not read {}", path.display()))?;
    serde_json::from_slice(&contents)
        .with_context(|| format!("Invalid CMake reply {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use serde_json::json;
    use tokio::{process::Command, time};
    use url::Url;

    use crate::{
        ide_language::{self, Language, LanguageEvent},
        kar_bridge::KarBridgeEvent,
    };

    #[tokio::test]
    #[ignore = "requires CMake, CTest, a C++ compiler and clangd"]
    async fn live_cmake_build_test_and_cpp_definition() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?.join("fixture with spaces");
        let build = root.join("build");
        std::fs::create_dir_all(root.join("include"))?;
        std::fs::write(
            root.join("CMakeLists.txt"),
            concat!(
                "cmake_minimum_required(VERSION 3.18)\n",
                "project(Probe LANGUAGES CXX)\n",
                "enable_testing()\n",
                "add_executable(probe main.cpp)\n",
                "add_executable(other other.cpp)\n",
                "target_include_directories(probe PRIVATE include)\n",
                "set_target_properties(probe PROPERTIES OUTPUT_NAME probe-renamed)\n",
                "add_test(NAME probe-build COMMAND probe)\n",
            ),
        )?;
        let source = "#include <answer.hpp>\nint main() { return answer() != 42; }\n";
        let main = root.join("main.cpp");
        let header = root.join("include/answer.hpp");
        std::fs::write(&main, source)?;
        std::fs::write(&header, "inline int answer() { return 42; }\n")?;
        std::fs::write(root.join("other.cpp"), "int main() { return 0; }\n")?;

        let targets = configure(&root, &build).await?;
        ensure!(
            targets
                .iter()
                .map(|item| item.name.as_str())
                .eq(["other", "probe"])
        );
        let probe = &targets[1];
        ensure!(probe.sources.contains(&main));
        ensure!(
            probe.program == build.join(format!("probe-renamed{}", std::env::consts::EXE_SUFFIX))
        );
        run_tool("cmake", build_arguments(&build, Some(&probe.name))).await?;
        ensure!(probe.program.is_file() && !targets[0].program.exists());
        run_tool(
            "ctest",
            vec![
                "--test-dir".into(),
                build.into_os_string(),
                "--no-tests=error".into(),
            ],
        )
        .await?;

        let uri = Url::from_file_path(main).expect("source URI");
        let definition = Url::from_file_path(header).expect("header URI");
        let (outgoing, incoming) = async_channel::unbounded();
        ide_language::start(root, Language::Cpp, outgoing);
        let KarBridgeEvent::Language(LanguageEvent::Ready { client, .. }) =
            time::timeout(Duration::from_secs(25), incoming.recv()).await??
        else {
            anyhow::bail!("clangd did not become ready");
        };
        let location = client
            .request(
                uri.clone(),
                Arc::from(source),
                "textDocument/definition",
                json!({
                    "textDocument": {"uri": uri.as_str()}, "position": {"line": 1, "character": 22},
                }),
            )
            .await?;
        ensure!(
            location.to_string().contains(definition.as_str()),
            "Unexpected definition: {location}"
        );
        let modified = source.replace("answer()", "unknown_symbol()");
        client.sync(uri, modified.clone());
        time::timeout(Duration::from_secs(10), async {
            loop {
                if let KarBridgeEvent::Language(LanguageEvent::Diagnostics { text, items, .. }) =
                    incoming.recv().await?
                    && &*text == modified
                    && items
                        .iter()
                        .any(|item| item.message.contains("unknown_symbol"))
                {
                    return Ok::<_, anyhow::Error>(());
                }
            }
        })
        .await??;
        client.stop();
        Ok(())
    }

    async fn run_tool(executable: &str, arguments: Vec<OsString>) -> Result<()> {
        let output = Command::new(executable)
            .args(arguments)
            .env("PATH", augmented_path_os())
            .output()
            .await?;
        ensure!(
            output.status.success(),
            "{executable} failed: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }
}
