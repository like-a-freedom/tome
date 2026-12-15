use anyhow::Result;

use super::PackageRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Manager {
    Bun,
    Npm,
    Uv,
    Pipx,
    Cargo,
    Brew,
}

impl Manager {
    pub const ALL: &'static [Manager] = &[
        Self::Bun,
        Self::Npm,
        Self::Uv,
        Self::Pipx,
        Self::Cargo,
        Self::Brew,
    ];

    pub fn executable(self) -> &'static str {
        match self {
            Self::Bun => "bun",
            Self::Npm => "npm",
            Self::Uv => "uv",
            Self::Pipx => "pipx",
            Self::Cargo => "cargo",
            Self::Brew => "brew",
        }
    }

    fn install_verbs(self) -> &'static [&'static str] {
        match self {
            Self::Bun => &["add", "-g"],
            Self::Npm => &["install", "-g"],
            Self::Uv => &["tool", "install"],
            Self::Pipx | Self::Cargo | Self::Brew => &["install"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    pub manager: Manager,
    pub ecosystem: String,
    pub package: String,
    pub args: Vec<String>,
}

impl InstallPlan {
    pub fn display_command(&self) -> String {
        format!("{} {}", self.manager.executable(), self.args.join(" "))
    }
}

pub fn preferred_managers(ecosystem: &str) -> &'static [Manager] {
    match ecosystem {
        "npm" => &[Manager::Bun, Manager::Npm],
        "python" => &[Manager::Uv, Manager::Pipx],
        "crates" => &[Manager::Cargo],
        "brew" => &[Manager::Brew],
        _ => &[],
    }
}

/// Select the first available manager for the package ecosystem. Absence of
/// the preferred manager selects the next one; a failed invocation never does.
pub fn build_plan(
    package: &PackageRef,
    available: impl Fn(Manager) -> bool,
) -> Result<Option<InstallPlan>> {
    let Some(manager) = preferred_managers(&package.ecosystem)
        .iter()
        .copied()
        .find(|manager| available(*manager))
    else {
        return Ok(None);
    };
    Ok(Some(plan_for(manager, package)))
}

/// Build the fallback plan after a manager failed. Callers must request new
/// consent before using it; unattended installation never retries.
pub fn build_retry_plan(
    package: &PackageRef,
    failed: Manager,
    available: impl Fn(Manager) -> bool,
) -> Result<Option<InstallPlan>> {
    let managers = preferred_managers(&package.ecosystem);
    let Some(position) = managers.iter().position(|manager| *manager == failed) else {
        return Ok(None);
    };
    let Some(manager) = managers[position + 1..]
        .iter()
        .copied()
        .find(|manager| available(*manager))
    else {
        return Ok(None);
    };
    Ok(Some(plan_for(manager, package)))
}

fn plan_for(manager: Manager, package: &PackageRef) -> InstallPlan {
    let args = manager
        .install_verbs()
        .iter()
        .map(|verb| (*verb).to_string())
        .chain(std::iter::once(package.package.clone()))
        .collect();
    InstallPlan {
        manager,
        ecosystem: package.ecosystem.clone(),
        package: package.package.clone(),
        args,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Interactive,
    TrustedSource,
}

#[derive(Debug, Clone)]
pub struct InstallRequest {
    pub plan: InstallPlan,
    pub declared: bool,
    pub source: String,
    pub retry: bool,
}

/// Unattended installation is limited to declared mappings from the named
/// source. An inferred mapping or a retry after failure needs a human.
pub fn may_install(request: &InstallRequest, consent: Consent, trusted_source: &str) -> bool {
    match consent {
        Consent::Interactive => true,
        Consent::TrustedSource => {
            request.declared && !request.retry && request.source == trusted_source
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn javascript_prefers_bun_then_npm() {
        assert_eq!(preferred_managers("npm"), &[Manager::Bun, Manager::Npm]);
    }

    #[test]
    fn python_prefers_uv_then_pipx() {
        assert_eq!(preferred_managers("python"), &[Manager::Uv, Manager::Pipx]);
    }

    #[test]
    fn rust_and_system_use_a_single_manager() {
        assert_eq!(preferred_managers("crates"), &[Manager::Cargo]);
        assert_eq!(preferred_managers("brew"), &[Manager::Brew]);
    }

    #[test]
    fn unknown_ecosystem_has_no_manager() {
        assert!(preferred_managers("mystery").is_empty());
    }

    #[test]
    fn plan_uses_bun_when_available() {
        let package = PackageRef::parse("npm:@giftsofprometheus/cli").unwrap();
        let plan = build_plan(&package, |manager| manager == Manager::Bun)
            .unwrap()
            .unwrap();
        assert_eq!(plan.manager, Manager::Bun);
        assert_eq!(plan.display_command(), "bun add -g @giftsofprometheus/cli");
    }

    #[test]
    fn plan_falls_back_to_npm_when_bun_is_absent() {
        let package = PackageRef::parse("npm:@giftsofprometheus/cli").unwrap();
        let plan = build_plan(&package, |manager| manager == Manager::Npm)
            .unwrap()
            .unwrap();
        assert_eq!(plan.manager, Manager::Npm);
        assert_eq!(
            plan.display_command(),
            "npm install -g @giftsofprometheus/cli"
        );
    }

    #[test]
    fn plan_is_absent_when_no_manager_is_available() {
        let package = PackageRef::parse("npm:some-package").unwrap();
        assert!(build_plan(&package, |_| false).unwrap().is_none());
    }

    #[test]
    fn retry_plan_selects_next_available_manager() {
        let package = PackageRef::parse("npm:@giftsofprometheus/cli").unwrap();
        let plan = build_retry_plan(&package, Manager::Bun, |manager| manager == Manager::Npm)
            .unwrap()
            .unwrap();
        assert_eq!(plan.manager, Manager::Npm);
        assert_eq!(
            plan.display_command(),
            "npm install -g @giftsofprometheus/cli"
        );
    }

    #[test]
    fn retry_plan_is_absent_when_no_further_manager_exists() {
        let package = PackageRef::parse("npm:@giftsofprometheus/cli").unwrap();
        assert!(
            build_retry_plan(&package, Manager::Npm, |_| true)
                .unwrap()
                .is_none()
        );
        let system = PackageRef::parse("brew:ffmpeg").unwrap();
        assert!(
            build_retry_plan(&system, Manager::Brew, |_| true)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn python_and_system_plan_arguments_are_direct() {
        let python = PackageRef::parse("python:some-cli").unwrap();
        let plan = build_plan(&python, |manager| manager == Manager::Uv)
            .unwrap()
            .unwrap();
        assert_eq!(plan.display_command(), "uv tool install some-cli");

        let system = PackageRef::parse("brew:ffmpeg").unwrap();
        let plan = build_plan(&system, |_| true).unwrap().unwrap();
        assert_eq!(plan.display_command(), "brew install ffmpeg");
    }

    #[test]
    fn interactive_consent_allows_any_plan() {
        let request = InstallRequest {
            plan: InstallPlan {
                manager: Manager::Bun,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["add".into(), "-g".into(), "some-package".into()],
            },
            declared: false,
            source: "owner/repo".to_string(),
            retry: false,
        };
        assert!(may_install(&request, Consent::Interactive, "owner/repo"));
    }

    #[test]
    fn trusted_source_allows_declared_install_from_that_source() {
        let request = InstallRequest {
            plan: InstallPlan {
                manager: Manager::Npm,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["install".into(), "-g".into(), "some-package".into()],
            },
            declared: true,
            source: "owner/repo".to_string(),
            retry: false,
        };
        assert!(may_install(&request, Consent::TrustedSource, "owner/repo"));
        assert!(!may_install(&request, Consent::TrustedSource, "other/repo"));
    }

    #[test]
    fn inferred_install_is_never_authorized_unattended() {
        let request = InstallRequest {
            plan: InstallPlan {
                manager: Manager::Npm,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["install".into(), "-g".into(), "some-package".into()],
            },
            declared: false,
            source: "owner/repo".to_string(),
            retry: false,
        };
        assert!(!may_install(&request, Consent::TrustedSource, "owner/repo"));
    }

    #[test]
    fn failed_bun_never_authorizes_unattended_npm_retry() {
        let request = InstallRequest {
            plan: InstallPlan {
                manager: Manager::Npm,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["install".into(), "-g".into(), "some-package".into()],
            },
            declared: true,
            source: "owner/repo".to_string(),
            retry: true,
        };
        assert!(!may_install(&request, Consent::TrustedSource, "owner/repo"));
    }
}
