//! Fills in a project from a local checkout: give a folder, get its name, remote, base branch and forge back, so
//! adding a project you already have on disk is one field. Nothing is stored; the board shows the result in the
//! project form for the user to check and save.
//!
//! git runs as the forge's does (plain.rs): a minimal environment, no prompts, hooks and fsmonitor off, and it only
//! reads — the repository's own config cannot make it run a program.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;
use tokio::time::timeout;

/// How long one git read may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// What a local checkout says about itself, in the project payload's terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Detected {
    /// A name for the board: the forge repository's name, else the folder's.
    pub name: String,
    /// The checkout's top folder (canonical).
    pub repo: String,
    /// The remote branches are pushed to: `origin` when there is one, else the only/first remote; empty without one.
    pub remote: String,
    /// The remote's default branch (`<remote>/HEAD`), else `main` or `master` when the checkout has one, else the
    /// current branch.
    pub base_branch: String,
    /// Where job branches start: `<remote>/<base_branch>` when that is fetched, else `<base_branch>`.
    pub base_ref: String,
    /// `github`, `gitlab`, `gitea` or `plain` (no remote, or a host that is none of these).
    pub forge: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// The forge API, only when it is not the forge's default (self-hosted GitLab or Gitea).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    /// The token reference the forge usually goes with (`env://GITHUB_TOKEN`, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Reads the checkout at `path` (an absolute folder on this machine).
pub async fn detect(path: &str) -> Result<Detected, String> {
    let path = Path::new(path.trim());

    if !path.is_absolute() {
        return Err("give the checkout's absolute path, like /home/me/app".to_owned());
    }

    if !path.is_dir() {
        return Err(format!("{} is not a folder on this machine", path.display()));
    }

    let hooks = tempfile::tempdir().map_err(|error| format!("cannot make a temporary folder: {error}"))?;
    let git = Git {
        dir: path.to_owned(),
        hooks: hooks.path().to_owned(),
    };

    let top = git
        .read(&["rev-parse", "--show-toplevel"])
        .await?
        .ok_or_else(|| format!("{} is not a git checkout", path.display()))?;
    let git = Git {
        dir: PathBuf::from(&top),
        ..git
    };

    let remotes: Vec<String> = git
        .read(&["remote"])
        .await?
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let remote = if remotes.iter().any(|name| name == "origin") {
        "origin".to_owned()
    } else {
        remotes.first().cloned().unwrap_or_default()
    };

    let base_branch = base_branch(&git, &remote).await?;

    let tracked = format!("refs/remotes/{remote}/{base_branch}");
    let base_ref = if !remote.is_empty() && git.has_ref(&tracked).await? {
        format!("{remote}/{base_branch}")
    } else {
        base_branch.clone()
    };

    let url = if remote.is_empty() {
        None
    } else {
        git.read(&["remote", "get-url", &remote]).await?
    };
    let forge = url.as_deref().and_then(forge_of);

    let folder = Path::new(&top)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".to_owned());
    let name = forge
        .as_ref()
        .and_then(|forge| forge.slug.rsplit('/').next().map(str::to_owned))
        .unwrap_or(folder);

    Ok(match forge {
        Some(forge) => Detected {
            name,
            repo: top,
            remote,
            base_branch,
            base_ref,
            forge: forge.kind.to_owned(),
            slug: Some(forge.slug),
            api: forge.api,
            token: Some(forge.token.to_owned()),
        },
        None => Detected {
            name,
            repo: top,
            remote: if remote.is_empty() { "origin".to_owned() } else { remote },
            base_branch,
            base_ref,
            forge: "plain".to_owned(),
            slug: None,
            api: None,
            token: None,
        },
    })
}

/// One level of folders, for the board's folder picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folders {
    /// The folder listed (canonical).
    pub path: String,
    /// Its parent, absent at the root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Whether `path` itself is a git checkout's top folder.
    pub git: bool,
    pub entries: Vec<Folder>,
    /// True when there were more than [`MAX_FOLDERS`] and the rest were left out.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folder {
    pub name: String,
    pub path: String,
    /// Holds a `.git` (a checkout's top folder).
    pub git: bool,
}

/// The most folders one listing returns.
pub const MAX_FOLDERS: usize = 1000;

/// Lists the sub-folders of `path` (the home folder when empty): names only, hidden ones left out, sorted, checkouts
/// marked. Files are never listed and nothing is read inside them.
pub async fn folders(path: Option<&str>) -> Result<Folders, String> {
    let start = match path.map(str::trim).filter(|path| !path.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "no home folder to start from: give a path".to_owned())?,
    };

    if !start.is_absolute() {
        return Err("give an absolute path, like /home/me".to_owned());
    }

    let dir = tokio::fs::canonicalize(&start)
        .await
        .map_err(|error| format!("cannot open {}: {error}", start.display()))?;

    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }

    let mut reader = tokio::fs::read_dir(&dir)
        .await
        .map_err(|error| format!("cannot list {}: {error}", dir.display()))?;
    let mut entries = Vec::new();
    let mut truncated = false;

    while let Some(entry) = reader
        .next_entry()
        .await
        .map_err(|error| format!("cannot list {}: {error}", dir.display()))?
    {
        let name = entry.file_name().to_string_lossy().into_owned();

        if name.starts_with('.') {
            continue;
        }

        let path = entry.path();

        // Follows links: a linked folder is a folder.
        if !tokio::fs::metadata(&path).await.is_ok_and(|meta| meta.is_dir()) {
            continue;
        }

        if entries.len() == MAX_FOLDERS {
            truncated = true;
            break;
        }

        let git = tokio::fs::symlink_metadata(path.join(".git")).await.is_ok();

        entries.push(Folder {
            name,
            path: path.to_string_lossy().into_owned(),
            git,
        });
    }

    entries.sort_by_key(|folder| folder.name.to_lowercase());

    Ok(Folders {
        git: tokio::fs::symlink_metadata(dir.join(".git")).await.is_ok(),
        parent: dir.parent().map(|parent| parent.to_string_lossy().into_owned()),
        path: dir.to_string_lossy().into_owned(),
        entries,
        truncated,
    })
}

/// The remote's default branch, else `main`/`master`, else the checked-out branch, else `main`.
async fn base_branch(git: &Git, remote: &str) -> Result<String, String> {
    if !remote.is_empty() {
        let head = format!("refs/remotes/{remote}/HEAD");

        if let Some(target) = git.read(&["symbolic-ref", "--quiet", "--short", &head]).await?
            && let Some(branch) = target.strip_prefix(&format!("{remote}/"))
            && !branch.is_empty()
        {
            return Ok(branch.to_owned());
        }
    }

    for candidate in ["main", "master"] {
        if git.has_ref(&format!("refs/heads/{candidate}")).await?
            || (!remote.is_empty() && git.has_ref(&format!("refs/remotes/{remote}/{candidate}")).await?)
        {
            return Ok(candidate.to_owned());
        }
    }

    Ok(git
        .read(&["symbolic-ref", "--quiet", "--short", "HEAD"])
        .await?
        .filter(|branch| !branch.is_empty())
        .unwrap_or_else(|| "main".to_owned()))
}

/// A forge a remote URL points at.
#[derive(Debug, PartialEq, Eq)]
struct Forge {
    kind: &'static str,
    slug: String,
    api: Option<String>,
    token: &'static str,
}

/// The forge of a remote URL: `git@host:owner/repo.git`, `ssh://git@host[:port]/owner/repo.git` or
/// `https://host/owner/repo[.git]`. github.com and gitlab.com are known by name, codeberg.org is Gitea; any other host
/// with `gitlab`, `gitea` or `forgejo` in its name is taken as a self-hosted one of those (API on the same host).
fn forge_of(url: &str) -> Option<Forge> {
    let (host, path) = if let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) {
        rest.split_once('/')?
    } else if let Some(rest) = url.strip_prefix("ssh://") {
        rest.split_once('/')?
    } else {
        // scp-like: [user@]host:path
        let (host, path) = url.split_once(':')?;

        if host.contains('/') {
            return None;
        }

        (host, path)
    };

    let host = host.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    let slug = path.trim_matches('/').trim_end_matches(".git").to_owned();

    if host.is_empty() || slug.split('/').filter(|part| !part.is_empty()).count() < 2 {
        return None;
    }

    let forge = |kind, api: Option<String>, token| Forge {
        kind,
        slug: slug.clone(),
        api,
        token,
    };

    Some(match host.as_str() {
        "github.com" => forge("github", None, "env://GITHUB_TOKEN"),
        "gitlab.com" => forge("gitlab", None, "env://GITLAB_TOKEN"),
        "codeberg.org" => forge(
            "gitea",
            Some("https://codeberg.org/api/v1".to_owned()),
            "env://GITEA_TOKEN",
        ),
        _ if host.contains("gitlab") => forge("gitlab", Some(format!("https://{host}/api/v4")), "env://GITLAB_TOKEN"),
        _ if host.contains("gitea") || host.contains("forgejo") => {
            forge("gitea", Some(format!("https://{host}/api/v1")), "env://GITEA_TOKEN")
        }
        _ => return None,
    })
}

/// git for reading a checkout: a minimal environment, no prompts, hooks and fsmonitor off.
struct Git {
    dir: PathBuf,
    /// An empty folder, where git looks for hooks.
    hooks: PathBuf,
}

impl Git {
    /// `Ok(Some(stdout))` when git succeeded, `Ok(None)` when it said no, `Err` when it could not run.
    async fn read(&self, args: &[&str]) -> Result<Option<String>, String> {
        let mut hooks_path = OsString::from("core.hooksPath=");
        hooks_path.push(&self.hooks);

        let mut command = Command::new("git");

        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", std::env::var_os("HOME").unwrap_or_default())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .current_dir(&self.dir)
            .args(["-c", "core.fsmonitor=false", "-c"])
            .arg(hooks_path)
            .args(args)
            .kill_on_drop(true);

        let output = timeout(GIT_TIMEOUT, command.output())
            .await
            .map_err(|_| format!("git {} took longer than {} s", args.join(" "), GIT_TIMEOUT.as_secs()))?
            .map_err(|error| format!("cannot run git: {error}"))?;

        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    async fn has_ref(&self, name: &str) -> Result<bool, String> {
        Ok(self.read(&["rev-parse", "--verify", "--quiet", name]).await?.is_some())
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command as StdCommand;

    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let output = StdCommand::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn remote_urls_name_their_forge_and_repository() {
        let github = forge_of("git@github.com:me/app.git").unwrap();
        assert_eq!(
            (github.kind, github.slug.as_str(), github.api),
            ("github", "me/app", None)
        );
        assert_eq!(github.token, "env://GITHUB_TOKEN");

        assert_eq!(forge_of("https://github.com/me/app").unwrap().slug, "me/app");
        assert_eq!(forge_of("ssh://git@github.com:22/me/app.git").unwrap().slug, "me/app");

        let gitlab = forge_of("https://gitlab.com/group/sub/app.git").unwrap();
        assert_eq!((gitlab.kind, gitlab.slug.as_str()), ("gitlab", "group/sub/app"));

        let codeberg = forge_of("git@codeberg.org:me/app.git").unwrap();
        assert_eq!(codeberg.kind, "gitea");
        assert_eq!(codeberg.api.as_deref(), Some("https://codeberg.org/api/v1"));

        let hosted = forge_of("git@gitlab.example.com:team/app.git").unwrap();
        assert_eq!(hosted.api.as_deref(), Some("https://gitlab.example.com/api/v4"));

        assert_eq!(forge_of("git@example.com:me/app.git"), None);
        assert_eq!(forge_of("/srv/git/app.git"), None);
        assert_eq!(forge_of("https://github.com/only-owner"), None);
    }

    #[tokio::test]
    async fn a_github_checkout_fills_in_its_name_remote_base_and_forge() {
        let root = tempfile::tempdir().unwrap();
        let remote = root.path().join("remote.git");
        let work = root.path().join("my-folder");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::create_dir_all(work.join("src")).unwrap();

        git(&remote, &["init", "-q", "--bare", "-b", "trunk"]);
        git(&work, &["init", "-q", "-b", "trunk"]);
        std::fs::write(work.join("a.txt"), "a").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "first"]);
        git(&work, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&work, &["push", "-q", "origin", "trunk"]);
        git(&work, &["fetch", "-q", "origin"]);
        git(&work, &["remote", "set-head", "origin", "trunk"]);
        // What the board sees: the GitHub URL, not the local path the test fetched from.
        git(&work, &["remote", "set-url", "origin", "git@github.com:me/the-app.git"]);

        // A sub-folder of the checkout is enough.
        let found = detect(work.join("src").to_str().unwrap()).await.unwrap();

        // Both canonical: git prints `C:/…` on Windows, `canonicalize` gives `\\?\C:\…`.
        assert_eq!(
            Path::new(&found.repo).canonicalize().unwrap(),
            work.canonicalize().unwrap()
        );
        assert_eq!(found.name, "the-app");
        assert_eq!(found.remote, "origin");
        assert_eq!(found.base_branch, "trunk");
        assert_eq!(found.base_ref, "origin/trunk");
        assert_eq!(found.forge, "github");
        assert_eq!(found.slug.as_deref(), Some("me/the-app"));
        assert_eq!(found.token.as_deref(), Some("env://GITHUB_TOKEN"));
    }

    #[tokio::test]
    async fn a_checkout_without_a_remote_is_a_plain_project_named_after_its_folder() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("notes");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);

        let found = detect(work.to_str().unwrap()).await.unwrap();

        assert_eq!(found.name, "notes");
        assert_eq!(found.forge, "plain");
        assert_eq!(found.base_branch, "main");
        assert_eq!(found.base_ref, "main");
        assert_eq!(found.remote, "origin");
    }

    #[tokio::test]
    async fn a_relative_path_a_missing_folder_and_a_folder_without_git_are_refused() {
        assert!(detect("relative/app").await.unwrap_err().contains("absolute"));
        let missing = tempfile::tempdir().unwrap().path().join("no-such-folder");
        assert!(
            detect(missing.to_str().unwrap())
                .await
                .unwrap_err()
                .contains("not a folder")
        );

        let empty = tempfile::tempdir().unwrap();
        assert!(
            detect(empty.path().to_str().unwrap())
                .await
                .unwrap_err()
                .contains("not a git checkout")
        );
    }

    #[tokio::test]
    async fn folders_lists_only_visible_sub_folders_sorted_with_checkouts_marked() {
        let root = tempfile::tempdir().unwrap();
        for dir in ["beta", "Alpha", ".hidden", "repo/.git"] {
            std::fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        std::fs::write(root.path().join("file.txt"), "x").unwrap();

        let listed = folders(Some(root.path().to_str().unwrap())).await.unwrap();
        let names: Vec<_> = listed.entries.iter().map(|f| (f.name.as_str(), f.git)).collect();

        assert_eq!(names, [("Alpha", false), ("beta", false), ("repo", true)]);
        assert_eq!(listed.path, root.path().canonicalize().unwrap().to_str().unwrap());
        assert!(listed.parent.is_some());
        assert!(!listed.git && !listed.truncated);

        let inside = folders(Some(&listed.entries[2].path)).await.unwrap();
        assert!(inside.git);

        assert!(folders(Some("relative")).await.unwrap_err().contains("absolute"));
        assert!(folders(Some("/no/such/folder/here")).await.is_err());
    }
}
