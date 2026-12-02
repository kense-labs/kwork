//! CTest registration and JUnit results.

use super::*;
use serde_json::Value;

pub(super) async fn discover(root: &Path) -> Result<Catalog> {
    let build = crate::cmake_project::build_directory(root);
    crate::cmake_project::configure(root, &build).await?;
    build_tests(root, &build).await?;
    let invocation = vec![
        "--test-dir".into(),
        build.into_os_string(),
        "--show-only=json-v1".into(),
    ];
    let result = command(root, "ctest", &invocation).await?;
    require_success("ctest --show-only", &result)?;
    let report: Value = serde_json::from_slice(&result.stdout).context("Invalid CTest listing")?;
    let graph = &report["backtraceGraph"];
    let tests = report["tests"]
        .as_array()
        .context("CTest did not return a test list")?;
    let cases = tests
        .iter()
        .filter_map(|test| {
            let name = test["name"].as_str()?.to_owned();
            let place = (|| {
                let node = &graph["nodes"][usize::try_from(test["backtrace"].as_u64()?).ok()?];
                let file =
                    graph["files"][usize::try_from(node["file"].as_u64()?).ok()?].as_str()?;
                location(
                    root,
                    root,
                    file,
                    usize::try_from(node["line"].as_u64()?).ok()?,
                    1,
                )
            })();
            Some(Case::new(root, Suite::CTest, name, place))
        })
        .collect();
    Ok(Catalog {
        cases,
        ..Catalog::default()
    })
}

async fn build_tests(root: &Path, build: &Path) -> Result<()> {
    let result = command(
        root,
        "cmake",
        &crate::cmake_project::build_arguments(build, None),
    )
    .await?;
    require_success("cmake --build", &result)
}

pub(super) async fn run(
    root: &Path,
    names: &[&str],
    all: bool,
) -> Result<Vec<(String, TestResult)>> {
    let build = crate::cmake_project::build_directory(root);
    build_tests(root, &build).await?;
    let temp = tempfile::tempdir()?;
    let report = temp.path().join("results.xml");
    let mut invocation = vec![
        "--test-dir".into(),
        build.into_os_string(),
        "--output-junit".into(),
        report.as_os_str().to_owned(),
        "--output-on-failure".into(),
        "--no-tests=error".into(),
    ];
    if !all {
        let escaped = names
            .iter()
            .map(|name| {
                let mut pattern = String::new();
                for ch in name.chars() {
                    if ".^$[](){}?*+|\\ ".contains(ch) && ch != ' ' {
                        pattern.push('\\');
                    }
                    pattern.push(ch);
                }
                pattern
            })
            .collect::<Vec<_>>()
            .join("|");
        invocation.extend(["-R".into(), format!("^({escaped})$").into()]);
    }
    let output = command(root, "ctest", &invocation).await?;
    let xml = std::fs::read_to_string(report).with_context(|| {
        format!(
            "CTest did not write a JUnit report\n{}",
            output_text(&output)
        )
    })?;
    let doc = roxmltree::Document::parse(&xml).context("Invalid CTest JUnit report")?;
    Ok(doc
        .descendants()
        .filter(|node| node.has_tag_name("testcase"))
        .filter_map(|node| {
            let name = node.attribute("name")?.to_owned();
            let outcome = if node.children().any(|child| child.has_tag_name("failure")) {
                Outcome::Failed
            } else if node.children().any(|child| child.has_tag_name("skipped"))
                || node.attribute("status") == Some("notrun")
            {
                Outcome::Skipped
            } else if node.children().any(|child| child.has_tag_name("error")) {
                Outcome::Error
            } else {
                Outcome::Passed
            };
            let details = node
                .children()
                .filter(|node| {
                    matches!(
                        node.tag_name().name(),
                        "failure" | "error" | "skipped" | "system-out" | "system-err"
                    ) && node.is_element()
                })
                .filter_map(|child| child.text().or_else(|| child.attribute("message")))
                .collect::<Vec<_>>()
                .join("\n");
            let mut result = TestResult::from_output(outcome, details);
            result.duration = node
                .attribute("time")
                .and_then(|value| value.parse::<f64>().ok())
                .and_then(|value| Duration::try_from_secs_f64(value).ok());
            Some((name, result))
        })
        .collect())
}
