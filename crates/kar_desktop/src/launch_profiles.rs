//! Per-target program arguments, working directories and environments.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Toolchain {
    Cargo,
    Cmake,
    Dotnet,
    K,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "toolchain", rename_all = "snake_case")]
pub(crate) enum TargetId {
    Cargo {
        package: PathBuf,
        name: String,
        example: bool,
    },
    Cmake {
        name: String,
    },
    Dotnet {
        project: PathBuf,
        framework: String,
    },
    K {
        entry: PathBuf,
    },
}

impl TargetId {
    pub(crate) fn toolchain(&self) -> Toolchain {
        match self {
            Self::Cargo { .. } => Toolchain::Cargo,
            Self::Cmake { .. } => Toolchain::Cmake,
            Self::Dotnet { .. } => Toolchain::Dotnet,
            Self::K { .. } => Toolchain::K,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WorkspaceLaunchProfiles {
    pub(crate) targets: Vec<TargetProfiles>,
    pub(crate) startup_targets: BTreeMap<Toolchain, TargetId>,
    pub(crate) dotnet_scope: Option<PathBuf>,
    pub(crate) dotnet_configuration: crate::dotnet_project::Configuration,
}

impl WorkspaceLaunchProfiles {
    pub(crate) fn profiles(&self, target: &TargetId) -> Option<&TargetProfiles> {
        self.targets.iter().find(|entry| &entry.target == target)
    }

    pub(crate) fn profiles_mut(&mut self, target: &TargetId) -> &mut TargetProfiles {
        if let Some(index) = self
            .targets
            .iter()
            .position(|entry| &entry.target == target)
        {
            return &mut self.targets[index];
        }
        self.targets.push(TargetProfiles {
            target: target.clone(),
            active: None,
            profiles: BTreeMap::new(),
        });
        self.targets.last_mut().expect("just added target profiles")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct TargetProfiles {
    pub(crate) target: TargetId,
    #[serde(default)]
    pub(crate) active: Option<String>,
    #[serde(default)]
    pub(crate) profiles: BTreeMap<String, LaunchOptions>,
}

impl TargetProfiles {
    pub(crate) fn active_options(&self) -> Option<&LaunchOptions> {
        self.profiles.get(self.active.as_deref()?)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LaunchOptions {
    pub(crate) args: Vec<String>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) env: BTreeMap<String, String>,
}

impl LaunchOptions {
    pub(crate) fn from_fields(args: &str, cwd: &str, env: &str) -> Result<Self> {
        let args =
            shell_words::split(args).context("Arguments contain an unmatched quote or escape.")?;
        let cwd = (!cwd.trim().is_empty()).then(|| PathBuf::from(cwd.trim()));
        let mut environment = BTreeMap::new();
        for (index, line) in env.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .with_context(|| format!("Environment line {} needs NAME=value.", index + 1))?;
            let key = key.trim();
            ensure!(
                valid_env_key(key),
                "Environment line {} has an invalid variable name.",
                index + 1
            );
            ensure!(
                !environment.contains_key(key),
                "Environment variable {key} is listed more than once."
            );
            environment.insert(key.to_owned(), value.to_owned());
        }
        Ok(Self {
            args,
            cwd,
            env: environment,
        })
    }

    pub(crate) fn resolve(&self, workspace: &Path, default_cwd: &Path) -> Result<ResolvedLaunch> {
        ensure!(
            self.args.iter().all(|arg| !arg.contains('\0')),
            "Arguments cannot contain null characters."
        );
        for (key, value) in &self.env {
            ensure!(
                valid_env_key(key) && !value.contains('\0'),
                "An environment variable is invalid."
            );
        }
        let cwd = self
            .cwd
            .as_deref()
            .map_or_else(|| default_cwd.to_owned(), |cwd| workspace.join(cwd));
        ensure!(
            cwd.is_dir(),
            "Working directory does not exist: {}",
            cwd.display()
        );
        Ok(ResolvedLaunch {
            cwd,
            args: self.args.clone(),
            env: self.env.clone(),
        })
    }
}

fn valid_env_key(key: &str) -> bool {
    !key.is_empty()
        && !key
            .chars()
            .any(|ch| ch == '=' || ch.is_whitespace() || ch.is_control())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedLaunch {
    pub(crate) cwd: PathBuf,
    pub(crate) args: Vec<String>,
    pub(crate) env: BTreeMap<String, String>,
}

impl ResolvedLaunch {
    pub(crate) fn defaults(cwd: PathBuf) -> Self {
        Self {
            cwd,
            args: Vec::new(),
            env: BTreeMap::new(),
        }
    }
}

pub(crate) fn relative_target(workspace: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(workspace).unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_fields_keep_empty_arguments_space_and_literal_environment_values() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let working = temp.path().join("work dir");
        std::fs::create_dir(&working)?;
        let profile = LaunchOptions::from_fields(
            r#""a b" "" '$(literal)' '青色'"#,
            "work dir",
            "MODE=dev=local\nLITERAL= $HOME ",
        )?
        .resolve(temp.path(), temp.path())?;
        assert_eq!(profile.args, ["a b", "", "$(literal)", "青色"]);
        assert_eq!(profile.cwd, working);
        assert_eq!(profile.env["MODE"], "dev=local");
        assert_eq!(profile.env["LITERAL"], " $HOME ");
        assert!(LaunchOptions::from_fields("'", "", "").is_err());
        assert!(LaunchOptions::from_fields("", "", "A=one\nA=two").is_err());
        assert!(
            LaunchOptions::from_fields("", "missing", "")?
                .resolve(temp.path(), temp.path())
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn desktop_preferences_reload_an_active_profile_for_only_the_same_target() -> Result<()> {
        let settings = tempfile::tempdir()?;
        let workspace = settings.path().join("workspace");
        let target = TargetId::K {
            entry: "main.k".into(),
        };
        let other = TargetId::K {
            entry: "src/alternate.k".into(),
        };
        let mut prefs = crate::prefs::DesktopPreferences::default();
        let saved = prefs.launch_profiles.entry(workspace.clone()).or_default();
        saved.startup_targets.insert(Toolchain::K, target.clone());
        let profile = saved.profiles_mut(&target);
        let options = LaunchOptions::from_fields("'my input'", "", "TOKEN=example")?;
        profile.profiles.insert("Local".into(), options.clone());
        profile.active = Some("Local".into());
        prefs.save(settings.path());

        let loaded = crate::prefs::DesktopPreferences::load(settings.path());
        let saved = &loaded.launch_profiles[&workspace];
        assert_eq!(saved.startup_targets[&Toolchain::K], target);
        assert_eq!(
            saved
                .profiles(&target)
                .and_then(TargetProfiles::active_options),
            Some(&options)
        );
        assert!(saved.profiles(&other).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = crate::prefs::DesktopPreferences::file_path(settings.path());
            assert_eq!(std::fs::metadata(path)?.permissions().mode() & 0o077, 0);
        }
        Ok(())
    }
}
