use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

use super::registry::{Tool, ToolResult};
use crate::llm::{FunctionDefinition, ToolDefinition};

pub struct DownloadSkillTool;

#[async_trait::async_trait]
impl Tool for DownloadSkillTool {
    fn name(&self) -> &str {
        "download_skill"
    }

    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            tool_type: "function".to_string(),
            function: FunctionDefinition {
                name: self.name().to_string(),
                description: "Download a public GitHub skill directory containing SKILL.md into ~/.gowork/skills. Supports https://github.com/owner/repo and folder links like /tree/main/path/to/skill. Downloads files only; never executes skill code.".to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "source": {"type": "string", "description": "Public GitHub repository or folder URL"},
                        "name": {"type": "string", "description": "Optional local folder name"}
                    },
                    "required": ["source"]
                }),
            },
        }
    }

    async fn execute(&self, args: Value) -> Result<ToolResult> {
        let source = args["source"].as_str().unwrap_or("").trim();
        if source.is_empty() {
            return Ok(failure("Error: source is required"));
        }
        let github = match GithubSource::parse(source) {
            Ok(source) => source,
            Err(error) => return Ok(failure(&error.to_string())),
        };
        let name = args["name"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| github.default_name());
        if !valid_name(&name) {
            return Ok(failure(
                "Error: name may contain only letters, numbers, dot, underscore, and hyphen",
            ));
        }

        let base = gowork_dir().join("skills");
        match download_github_folder(&github, &base, &name, Some("SKILL.md")).await {
            Ok(path) => Ok(ToolResult {
                success: true,
                output: format!(
                    "Skill downloaded to {}. Review its SKILL.md before use. Files were downloaded only; no code was executed.",
                    path.display()
                ),
            }),
            Err(error) => Ok(failure(&format!("Skill download failed: {error:#}"))),
        }
    }
}

pub struct DownloadMcpTool;

#[async_trait::async_trait]
impl Tool for DownloadMcpTool {
    fn name(&self) -> &str {
        "download_mcp"
    }

    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            tool_type: "function".to_string(),
            function: FunctionDefinition {
                name: self.name().to_string(),
                description: "Download an MCP server package without running it. Accepts a public GitHub repository/folder URL or npm:<package>[@version]. GitHub sources are saved under ~/.gowork/mcp; npm sources are saved as a package tarball there. Does not install dependencies, register, or start the server.".to_string(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "source": {"type": "string", "description": "GitHub HTTPS URL or npm package spec, for example npm:@modelcontextprotocol/server-filesystem@latest"},
                        "name": {"type": "string", "description": "Optional local folder name"}
                    },
                    "required": ["source"]
                }),
            },
        }
    }

    async fn execute(&self, args: Value) -> Result<ToolResult> {
        let source = args["source"].as_str().unwrap_or("").trim();
        if source.is_empty() {
            return Ok(failure("Error: source is required"));
        }

        let root = gowork_dir().join("mcp");
        let requested_name = args["name"].as_str().map(str::to_string);
        let outcome = if let Some(package_spec) = source.strip_prefix("npm:") {
            download_npm_package(package_spec, requested_name.as_deref(), &root).await
        } else {
            match GithubSource::parse(source) {
                Ok(github) => {
                    let name = requested_name.unwrap_or_else(|| github.default_name());
                    if !valid_name(&name) {
                        return Ok(failure(
                            "Error: name may contain only letters, numbers, dot, underscore, and hyphen",
                        ));
                    }
                    download_github_folder(&github, &root, &name, None).await
                }
                Err(error) => Err(error),
            }
        };

        match outcome {
            Ok(path) => Ok(ToolResult {
                success: true,
                output: format!(
                    "MCP package downloaded to {}. It was not installed, registered, or started; inspect it before enabling it.",
                    path.display()
                ),
            }),
            Err(error) => Ok(failure(&format!("MCP download failed: {error:#}"))),
        }
    }
}

fn failure(message: &str) -> ToolResult {
    ToolResult {
        success: false,
        output: message.to_string(),
    }
}

fn gowork_dir() -> PathBuf {
    dirs::home_dir()
        .map(|home| home.join(".gowork"))
        .unwrap_or_else(|| PathBuf::from(".gowork"))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[derive(Debug)]
struct GithubSource {
    repo_url: String,
    branch: Option<String>,
    subpath: Option<String>,
    repo_name: String,
}

impl GithubSource {
    fn parse(source: &str) -> Result<Self> {
        let source = source
            .split(['?', '#'])
            .next()
            .unwrap_or(source)
            .trim_end_matches('/');
        let path = source
            .strip_prefix("https://github.com/")
            .ok_or_else(|| anyhow!("Only public https://github.com URLs are supported"))?;
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() < 2 || !valid_repo_part(parts[0]) || !valid_repo_part(parts[1]) {
            return Err(anyhow!(
                "Expected https://github.com/owner/repository[/tree/branch/folder]"
            ));
        }

        let owner = parts[0];
        let repo = parts[1].trim_end_matches(".git");
        let (branch, subpath) = if parts.len() >= 5 && parts[2] == "tree" {
            let branch = urlencoding::decode(parts[3])?.into_owned();
            let subpath = parts[4..]
                .iter()
                .map(|part| urlencoding::decode(part).map(|value| value.into_owned()))
                .collect::<std::result::Result<Vec<_>, _>>()?
                .join("/");
            validate_relative_path(&subpath)?;
            (Some(branch), Some(subpath))
        } else if parts.len() == 2 {
            (None, None)
        } else {
            return Err(anyhow!(
                "Use a repository URL or a GitHub /tree/<branch>/<folder> URL"
            ));
        };

        Ok(Self {
            repo_url: format!("https://github.com/{owner}/{repo}.git"),
            branch,
            subpath,
            repo_name: repo.to_string(),
        })
    }

    fn default_name(&self) -> String {
        self.subpath
            .as_deref()
            .and_then(|path| path.rsplit('/').next())
            .unwrap_or(&self.repo_name)
            .to_string()
    }
}

fn valid_repo_part(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn validate_relative_path(path: &str) -> Result<()> {
    let path = Path::new(path);
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(anyhow!("Invalid repository folder path"));
    }
    Ok(())
}

async fn download_github_folder(
    source: &GithubSource,
    base: &Path,
    name: &str,
    required_file: Option<&str>,
) -> Result<PathBuf> {
    ensure_private_dir(base)?;
    let destination = base.join(name);
    if destination.exists() {
        return Err(anyhow!(
            "Destination already exists: {}",
            destination.display()
        ));
    }

    let temp = base.join(format!(".download-{}", Uuid::new_v4()));
    let mut clone = Command::new("git");
    clone
        .args(["clone", "--depth", "1", "--filter=blob:none", "--sparse"])
        .kill_on_drop(true);
    if let Some(branch) = &source.branch {
        clone.arg("--branch").arg(branch);
    }
    clone.arg(&source.repo_url).arg(&temp);
    let clone_output = run_bounded(clone, "git clone").await?;
    if !clone_output.status.success() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(anyhow!(
            "{}",
            String::from_utf8_lossy(&clone_output.stderr).trim()
        ));
    }

    if let Some(subpath) = &source.subpath {
        let mut sparse = Command::new("git");
        sparse
            .arg("-C")
            .arg(&temp)
            .args(["sparse-checkout", "set", "--no-cone"])
            .arg(subpath)
            .kill_on_drop(true);
        let sparse_output = run_bounded(sparse, "git sparse checkout").await?;
        if !sparse_output.status.success() {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(anyhow!(
                "{}",
                String::from_utf8_lossy(&sparse_output.stderr).trim()
            ));
        }
    }

    let source_dir = source
        .subpath
        .as_deref()
        .map(|path| temp.join(path))
        .unwrap_or_else(|| temp.clone());
    if !source_dir.is_dir() {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(anyhow!(
            "The requested folder was not found in the repository"
        ));
    }
    if let Some(required) = required_file {
        if !source_dir.join(required).is_file() {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(anyhow!("The requested folder does not contain {required}"));
        }
    }

    if contains_symlink(&source_dir)? {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(anyhow!(
            "Download refused: repository contains a symbolic link"
        ));
    }

    if source.subpath.is_none() {
        std::fs::remove_dir_all(temp.join(".git"))
            .context("Could not remove downloaded Git metadata")?;
    }
    std::fs::rename(&source_dir, &destination).with_context(|| {
        format!(
            "Could not move downloaded files to {}",
            destination.display()
        )
    })?;
    if temp.exists() {
        let _ = std::fs::remove_dir_all(&temp);
    }
    Ok(destination)
}

fn contains_symlink(path: &Path) -> Result<bool> {
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let metadata = std::fs::symlink_metadata(entry.path())?;
        if metadata.file_type().is_symlink() {
            return Ok(true);
        }
        if metadata.is_dir() && contains_symlink(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn run_bounded(mut command: Command, label: &str) -> Result<std::process::Output> {
    tokio::time::timeout(Duration::from_secs(300), command.output())
        .await
        .with_context(|| format!("{label} timed out after 300 seconds"))?
        .with_context(|| format!("Could not run {label}; install Git and try again"))
}

async fn download_npm_package(
    spec: &str,
    requested_name: Option<&str>,
    root: &Path,
) -> Result<PathBuf> {
    let (package, version) = parse_npm_spec(spec)?;
    let local_name = requested_name
        .map(str::to_string)
        .unwrap_or_else(|| package.trim_start_matches('@').replace('/', "-"));
    if !valid_name(&local_name) {
        return Err(anyhow!("Invalid local package name"));
    }
    ensure_private_dir(root)?;
    let destination = root.join(&local_name);
    if destination.exists() {
        return Err(anyhow!(
            "Destination already exists: {}",
            destination.display()
        ));
    }
    ensure_private_dir(&destination)?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("gowork-mcp-downloader/1.0")
        .build()?;
    let encoded_name = urlencoding::encode(&package);
    let metadata: Value = client
        .get(format!("https://registry.npmjs.org/{encoded_name}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .context("Could not read npm package metadata")?;

    let resolved_version = metadata["dist-tags"][&version].as_str().unwrap_or(&version);
    let tarball = metadata["versions"][resolved_version]["dist"]["tarball"]
        .as_str()
        .ok_or_else(|| anyhow!("Version {resolved_version} was not found in npm registry"))?;
    let response = client.get(tarball).send().await?.error_for_status()?;
    const MAX_PACKAGE_BYTES: u64 = 100 * 1024 * 1024;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_PACKAGE_BYTES)
    {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(anyhow!("Package exceeds the 100 MiB download limit"));
    }
    let bytes = response.bytes().await?;
    if bytes.len() as u64 > MAX_PACKAGE_BYTES {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(anyhow!("Package exceeds the 100 MiB download limit"));
    }

    let archive = destination.join(format!(
        "{}-{}.tgz",
        local_name,
        safe_version(resolved_version)
    ));
    std::fs::write(&archive, &bytes).context("Could not save npm tarball")?;
    Ok(archive)
}

fn parse_npm_spec(spec: &str) -> Result<(String, String)> {
    let spec = spec.trim();
    let (package, version) = if spec.starts_with('@') {
        let slash = spec
            .find('/')
            .ok_or_else(|| anyhow!("Scoped npm package must include a name after /"))?;
        match spec[slash + 1..].rfind('@') {
            Some(index) => (&spec[..slash + 1 + index], &spec[slash + 2 + index..]),
            None => (spec, "latest"),
        }
    } else {
        match spec.rfind('@') {
            Some(index) => (&spec[..index], &spec[index + 1..]),
            None => (spec, "latest"),
        }
    };
    if package.is_empty()
        || package.contains("..")
        || !package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '/' | '-' | '_' | '.'))
    {
        return Err(anyhow!("Invalid npm package spec"));
    }
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
    {
        return Err(anyhow!("Invalid npm version or dist-tag"));
    }
    Ok((package.to_string(), version.to_string()))
}

fn safe_version(version: &str) -> String {
    version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn ensure_private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)
        .with_context(|| format!("Could not create {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
