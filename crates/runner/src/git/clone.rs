//! The runner's own clone of a forge repository, for a job on a project that has no checkout on this machine.
//!
//! There is one bare clone per repository, `<work folder>/.repos/<key>`, reused by every job on it. Before a job
//! the runner fetches it (`git fetch --prune origin`), and the job's worktree is made from it, on the remote's copy of
//! the branch when the remote has one and on the remote's base branch when it has not. When the job is done the runner
//! pushes `refs/heads/<branch>` to the remote, without force: a remote that has moved on is a failed job, not a
//! lost commit.
//!
//! The forge token is resolved by the runner (`env://NAME`, from its own environment) and handed to git only in the
//! environment of the runner's own fetch and push, as a basic-auth header scoped to the repository's URL
//! (`GIT_CONFIG_*`). It is never put on a command line or in the clone's config, and the agent never gets it. Git
//! may not ask for a password, run a credential helper, speak any protocol but https, or follow a redirect with the
//! header.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex, PoisonError};

use harness_useful_kanban_protocol::RepoClone;

use super::{CHECKOUT_TIMEOUT, Git, Scope, check_name};
use crate::env::Vars;
use crate::text::{MAX_SUMMARY_BYTES, cut};

/// The folder in the work folder that holds the clones, one per repository key.
pub const REPOS: &str = ".repos";

/// The runner's environment variable that lets it clone a `file://` URL, for a mirror on its own disk and for the
/// tests. Without it only `https://` is cloned: a URL is the daemon's to name, and git must not be asked to run what a
/// URL like `ext::sh -c ...` names.
pub const ALLOW_FILE_REMOTES: &str = "HARNESS_KANBAN_ALLOW_FILE_REMOTES";

/// The longest key of a clone, in bytes.
const MAX_KEY_BYTES: usize = 200;

/// What the clone fetches: every branch of the remote, as a remote-tracking branch.
const FETCH_REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";

/// The user name of the basic-auth header when the daemon names none.
const DEFAULT_TOKEN_USER: &str = "x-access-token";

/// What the runner's own environment may lend its network git: where the proxy is and which certificates to trust.
const NETWORK_VARS: [&str; 12] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "GIT_SSL_CAINFO",
    "GIT_SSL_CAPATH",
];

/// The repositories a job is working on, one job at a time each while it fetches and makes its worktree.
#[derive(Debug, Default)]
pub struct RepoLocks {
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl RepoLocks {
    /// Waits for its turn on the repository `key`; the turn ends when the guard is dropped.
    pub(super) async fn lock(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let mutex = {
            let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);

            Arc::clone(locks.entry(key.to_owned()).or_default())
        };

        mutex.lock_owned().await
    }
}

/// Where a job's branch comes from and goes to: a forge repository, and how to reach it.
#[derive(Clone)]
pub struct Remote {
    url: String,
    key: String,
    base_branch: String,
    push: bool,
    /// The `Authorization` header git sends to `url`, when the repository needs a token.
    header: Option<String>,
    /// What must not show up in anything reported: the token and the encoded form of it that git sends.
    secrets: Vec<String>,
    /// `file://` is allowed too.
    allow_file: bool,
    /// What the runner's environment lends its network git ([`NETWORK_VARS`]).
    network: Vars,
}

impl fmt::Debug for Remote {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Remote")
            .field("url", &self.url)
            .field("key", &self.key)
            .field("base_branch", &self.base_branch)
            .field("push", &self.push)
            .field("token", &self.header.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

impl Remote {
    /// Checks what the daemon sent and resolves the token with the runner's own `environment` (`env://NAME`). Nothing
    /// is run or fetched yet.
    pub fn new(clone: &RepoClone, environment: &[(OsString, OsString)]) -> Result<Self, String> {
        check_key(&clone.key)?;
        check_name("base branch", &clone.base_branch)?;

        let allow_file = environment
            .iter()
            .any(|(name, value)| name.as_os_str() == ALLOW_FILE_REMOTES && value.as_os_str() == "1");

        check_url(&clone.url, allow_file)?;

        let mut secrets = Vec::new();
        let mut header = None;

        if !clone.token.is_empty() {
            let token = resolve_token(&clone.token, environment)?;
            let user = if clone.token_user.is_empty() {
                DEFAULT_TOKEN_USER
            } else {
                &clone.token_user
            };

            if user.contains(':') || user.chars().any(char::is_control) {
                return Err("the token's user name must not hold a `:` or a control character".to_owned());
            }

            if token.chars().any(char::is_control) {
                return Err("the forge token must not hold a control character".to_owned());
            }

            let encoded = base64(format!("{user}:{token}").as_bytes());

            header = Some(format!("Authorization: Basic {encoded}"));
            secrets = vec![token, encoded];
        }

        let network = environment
            .iter()
            .filter(|(name, value)| !value.is_empty() && NETWORK_VARS.iter().any(|known| name.as_os_str() == *known))
            .cloned()
            .collect();

        Ok(Self {
            url: clone.url.clone(),
            key: clone.key.clone(),
            base_branch: clone.base_branch.clone(),
            push: clone.push,
            header,
            secrets,
            allow_file,
            network,
        })
    }

    /// The repository's key, which names its clone.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// True when the job's branch is pushed once the job is done.
    pub fn pushes(&self) -> bool {
        self.push
    }

    /// The values to mask in everything the runner reports: the token and its encoded form.
    pub fn secrets(&self) -> &[String] {
        &self.secrets
    }

    /// The clone of this repository under the work folder `work_dir`.
    pub fn cache_dir(&self, work_dir: &Path) -> PathBuf {
        work_dir.join(REPOS).join(&self.key)
    }

    /// Makes the bare clone when it is not there yet, points it at the remote and fetches. Returns its folder.
    ///
    /// The clone's config holds the URL and the fetch refspec, never the token. A clone that an earlier, interrupted
    /// run left half made is completed; one that was fetched before is fetched again, and what the remote deleted is
    /// pruned.
    pub(super) async fn sync(&self, git: &Git, work_dir: &Path) -> Result<PathBuf, String> {
        let cache = self.cache_dir(work_dir);

        tokio::fs::create_dir_all(&cache)
            .await
            .map_err(|error| format!("cannot create the clone {}: {error}", cache.display()))?;

        if !cache.join("HEAD").is_file() {
            let init = ["init", "--quiet", "--bare", "--template=", "--initial-branch=main"];

            self.step(git, &cache, false, &init, "cannot make the clone").await?;
        }

        let url = ["config", "remote.origin.url", &self.url];
        let refspec = ["config", "--replace-all", "remote.origin.fetch", FETCH_REFSPEC];

        self.step(git, &cache, false, &url, "cannot set up the clone").await?;
        self.step(git, &cache, false, &refspec, "cannot set up the clone")
            .await?;

        let what = format!("cannot fetch {}", self.url);

        self.step(
            git,
            &cache,
            true,
            &["fetch", "--prune", "--no-recurse-submodules", "origin"],
            &what,
        )
        .await?;

        Ok(cache)
    }

    /// The ref a job's `branch` starts from, in the fetched clone `cache`: the branch itself when the clone has it, else
    /// the remote's copy of it (another runner worked on it), else the remote's base branch.
    pub(super) async fn start_ref(&self, git: &Git, cache: &Path, branch: &str) -> Result<String, String> {
        self.check_ref(git, cache, "branch", branch).await?;
        self.check_ref(git, cache, "base branch", &self.base_branch).await?;

        self.catch_up(git, cache, branch).await?;

        let candidates = [
            format!("refs/heads/{branch}"),
            format!("refs/remotes/origin/{branch}"),
            format!("refs/remotes/origin/{}", self.base_branch),
        ];

        for candidate in candidates {
            if self.commit_of(git, cache, &candidate).await?.is_some() {
                return Ok(candidate);
            }
        }

        Err(format!(
            "the base branch {} does not exist on {}",
            self.base_branch, self.url
        ))
    }

    /// Moves this clone's own copy of `branch` up to the remote's when the remote is strictly ahead of it — a reviewer
    /// pushed a fix-up to the pull request, say — so the next job builds on what the remote has and its push
    /// fast-forwards. A copy that has diverged from the remote's is left as it is (its push is then refused, never
    /// forced), and so is one the remote does not have.
    async fn catch_up(&self, git: &Git, cache: &Path, branch: &str) -> Result<(), String> {
        let local = format!("refs/heads/{branch}");
        let tracked = format!("refs/remotes/origin/{branch}");

        let (Some(mine), Some(theirs)) = (
            self.commit_of(git, cache, &local).await?,
            self.commit_of(git, cache, &tracked).await?,
        ) else {
            return Ok(());
        };

        if mine == theirs {
            return Ok(());
        }

        let behind = git
            .run(Scope::Repo(cache), &["merge-base", "--is-ancestor", &mine, &theirs])
            .await
            .map_err(|error| format!("cannot run git: {error}"))?
            .status
            .success();

        if behind {
            // The old value guards the move: it happens only if nothing changed the branch since it was read.
            self.step(
                git,
                cache,
                false,
                &["update-ref", &local, &theirs, &mine],
                "move the branch up to the remote's",
            )
            .await?;
        }

        Ok(())
    }

    /// Pushes `refs/heads/<branch>` of the clone `cache` to the remote, as it is: never forced, never from a worktree.
    /// Nothing happens when the remote has the branch at this commit already.
    pub(super) async fn push(&self, git: &Git, cache: &Path, branch: &str) -> Result<(), String> {
        let failed = |why: &str| format!("pushing {branch} to {} failed: {why}", self.url);

        let local = format!("refs/heads/{branch}");
        let tracked = format!("refs/remotes/origin/{branch}");

        let Some(head) = self.commit_of(git, cache, &local).await.map_err(|why| failed(&why))? else {
            return Err(failed("the branch has no commit"));
        };

        if self.commit_of(git, cache, &tracked).await.map_err(|why| failed(&why))? == Some(head) {
            return Ok(());
        }

        // The refspec names the one branch, with no `+`; tags go only when asked for.
        let refspec = format!("{local}:{local}");
        let args = [
            "push",
            "--no-follow-tags",
            "--no-recurse-submodules",
            "origin",
            &refspec,
        ];

        let pushed = git
            .run_with(CHECKOUT_TIMEOUT, Scope::Repo(cache), &args, &self.network_env())
            .await
            .map_err(|error| failed(&self.scrub(&error.to_string())))?;

        if !pushed.status.success() {
            return Err(failed(&self.stderr(&pushed)));
        }

        Ok(())
    }

    /// The commit `name` is, when the clone has it.
    async fn commit_of(&self, git: &Git, cache: &Path, name: &str) -> Result<Option<String>, String> {
        let wanted = format!("{name}^{{commit}}");

        let output = git
            .run(Scope::Repo(cache), &["rev-parse", "--verify", "--quiet", &wanted])
            .await
            .map_err(|error| format!("cannot run git: {error}"))?;

        if !output.status.success() {
            return Ok(None);
        }

        Ok(Some(String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    /// Refuses a `name` git would not take as a branch, which also keeps `:` and `*` out of a refspec.
    async fn check_ref(&self, git: &Git, cache: &Path, what: &str, name: &str) -> Result<(), String> {
        check_name(what, name)?;

        let full = format!("refs/heads/{name}");

        let valid = git
            .run(Scope::Repo(cache), &["check-ref-format", &full])
            .await
            .map_err(|error| format!("cannot run git: {error}"))?
            .status
            .success();

        if valid {
            Ok(())
        } else {
            Err(format!(
                "refusing the {what} `{name}`: git does not take it as a branch name"
            ))
        }
    }

    /// Runs one git in the clone; `network` gives it the environment to reach the remote.
    async fn step(&self, git: &Git, cache: &Path, network: bool, args: &[&str], what: &str) -> Result<Output, String> {
        let extra = if network { self.network_env() } else { Vars::new() };

        let output = git
            .run_with(CHECKOUT_TIMEOUT, Scope::Repo(cache), args, &extra)
            .await
            .map_err(|error| format!("{what}: {}", self.scrub(&error.to_string())))?;

        if !output.status.success() {
            return Err(format!("{what}: {}", self.stderr(&output)));
        }

        Ok(output)
    }

    /// The environment of the runner's fetch and push, and of no other git: the protocols it may speak, config that
    /// switches off every way git could ask for a password, and the token's header scoped to the repository's URL.
    fn network_env(&self) -> Vars {
        let mut config = vec![
            ("credential.helper".to_owned(), String::new()),
            ("core.askPass".to_owned(), String::new()),
        ];

        if let Some(header) = &self.header {
            config.push((format!("http.{}.extraHeader", self.url), header.clone()));
            // The header goes with the first request only if no redirect can carry it elsewhere.
            config.push(("http.followRedirects".to_owned(), "false".to_owned()));
        }

        let protocols = if self.allow_file { "https:file" } else { "https" };

        let mut env: Vars = vec![
            ("GIT_ALLOW_PROTOCOL".into(), protocols.into()),
            ("GIT_CONFIG_COUNT".into(), config.len().to_string().into()),
        ];

        for (index, (key, value)) in config.into_iter().enumerate() {
            env.push((format!("GIT_CONFIG_KEY_{index}").into(), key.into()));
            env.push((format!("GIT_CONFIG_VALUE_{index}").into(), value.into()));
        }

        env.extend(self.network.iter().cloned());

        env
    }

    /// git's error text without a line that holds the token, cut to the size of a failure message.
    fn stderr(&self, output: &Output) -> String {
        cut(
            self.scrub(String::from_utf8_lossy(&output.stderr).trim()).trim(),
            MAX_SUMMARY_BYTES,
        )
    }

    /// `text` without the lines that hold the token or its encoded form. Git does not print them; this is for the day
    /// it does.
    fn scrub(&self, text: &str) -> String {
        text.lines()
            .filter(|line| !self.secrets.iter().any(|secret| line.contains(secret.as_str())))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The token `reference` (`env://NAME`) names, from the runner's own `environment`.
fn resolve_token(reference: &str, environment: &[(OsString, OsString)]) -> Result<String, String> {
    let references = std::collections::BTreeMap::from([("GIT_TOKEN".to_owned(), reference.to_owned())]);
    let resolved = crate::secrets::resolve(&references, environment)?;

    resolved
        .vars
        .into_iter()
        .next()
        .map(|(_, value)| value.to_string_lossy().into_owned())
        .ok_or_else(|| format!("cannot resolve `{reference}`"))
}

/// Refuses a key that is not a plain relative path of safe segments: it names a folder under `.repos`.
pub fn check_key(key: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("refusing the repository key `{key}`: {why}"));

    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return refuse(&format!("it must be 1 to {MAX_KEY_BYTES} bytes long"));
    }

    for segment in key.split('/') {
        if matches!(segment, "" | "." | ".." | ".git") {
            return refuse("it has an empty, `.`, `..` or `.git` segment");
        }

        let plain = segment
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_'));

        if !plain {
            return refuse("it may only hold lowercase letters, digits, `.`, `-`, `_` and `/`");
        }
    }

    Ok(())
}

/// Refuses a URL the runner does not clone: it must be `https://` (and `file://` where [`ALLOW_FILE_REMOTES`] says
/// so), hold no credentials and nothing git could read as more than a URL.
fn check_url(url: &str, allow_file: bool) -> Result<(), String> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("refusing the clone URL: it has a space or a control character".to_owned());
    }

    if let Some(rest) = url.strip_prefix("https://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();

        if authority.contains('@') {
            return Err("refusing the clone URL: it must not hold credentials; the token goes with the job".to_owned());
        }

        if authority.is_empty() {
            return Err("refusing the clone URL: it has no host".to_owned());
        }

        return Ok(());
    }

    if allow_file && url.starts_with("file://") {
        return Ok(());
    }

    Err("refusing the clone URL: only https:// URLs are cloned".to_owned())
}

/// `bytes` as standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let triple = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));

        for position in 0..4 {
            // A chunk of n bytes makes n + 1 characters; the rest is padding.
            if position <= chunk.len() {
                let index = (triple >> (18 - 6 * position)) & 0x3f;

                text.push(char::from(ALPHABET[index as usize]));
            } else {
                text.push('=');
            }
        }
    }

    text
}

#[cfg(test)]
mod tests {
    use std::process::Command as StdCommand;

    use tempfile::TempDir;

    use super::super::{Cleanup, Worktree, sweep_worktrees};
    use super::*;

    const TOKEN: &str = "ghp_supersecret123";

    fn run(dir: &Path, args: &[&str]) -> String {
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

        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// What the runner's git gets in these tests: where to find git.
    fn env() -> Vars {
        vec![("PATH".into(), std::env::var_os("PATH").unwrap_or_default())]
    }

    /// The runner's own environment: it may clone from disk, and it holds a forge token.
    fn runner_env() -> Vars {
        vec![
            (ALLOW_FILE_REMOTES.into(), "1".into()),
            ("FORGE_TOKEN".into(), TOKEN.into()),
        ]
    }

    /// A remote on disk (bare) that has `main` with one commit, and a checkout of it to change it with.
    struct Forge {
        _dir: TempDir,
        bare: PathBuf,
        checkout: PathBuf,
    }

    impl Forge {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let bare = dir.path().join("remote.git");
            let checkout = dir.path().join("checkout");

            std::fs::create_dir(&bare).unwrap();
            std::fs::create_dir(&checkout).unwrap();
            run(&bare, &["init", "--quiet", "--bare", "--initial-branch=main"]);
            run(&checkout, &["init", "--quiet", "--initial-branch=main"]);
            std::fs::write(checkout.join("a.txt"), "a").unwrap();
            run(&checkout, &["add", "."]);
            run(&checkout, &["commit", "--quiet", "-m", "first"]);
            run(&checkout, &["remote", "add", "origin", bare.to_str().unwrap()]);
            run(&checkout, &["push", "--quiet", "origin", "main"]);

            Self {
                _dir: dir,
                bare,
                checkout,
            }
        }

        fn url(&self) -> String {
            format!("file://{}", self.bare.display())
        }

        /// A commit on `branch` of the remote, made from `from` (a ref of the checkout), pushed to the remote.
        fn commit(&self, branch: &str, from: &str, file: &str) -> String {
            run(&self.checkout, &["checkout", "--quiet", "-B", branch, from]);
            std::fs::write(self.checkout.join(file), file).unwrap();
            run(&self.checkout, &["add", "."]);
            run(&self.checkout, &["commit", "--quiet", "-m", file]);
            run(&self.checkout, &["push", "--quiet", "--force", "origin", branch]);

            run(&self.checkout, &["rev-parse", "HEAD"])
        }

        fn branch(&self, branch: &str) -> Option<String> {
            let output = StdCommand::new("git")
                .args(["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")])
                .current_dir(&self.bare)
                .output()
                .unwrap();

            output
                .status
                .success()
                .then(|| String::from_utf8(output.stdout).unwrap().trim().to_owned())
        }
    }

    fn clone_of(forge: &Forge, key: &str, token: &str, push: bool) -> RepoClone {
        RepoClone {
            url: forge.url(),
            key: key.to_owned(),
            base_branch: "main".to_owned(),
            token: token.to_owned(),
            token_user: "x-access-token".to_owned(),
            push,
        }
    }

    fn remote(forge: &Forge, push: bool) -> Remote {
        Remote::new(&clone_of(forge, "git.example/acme/app", "", push), &runner_env()).unwrap()
    }

    async fn add(
        remote: &Remote,
        locks: &RepoLocks,
        work: &Path,
        job_id: i64,
        branch: &str,
    ) -> Result<Worktree, String> {
        Worktree::add_clone(remote, locks, work, job_id, branch, &env()).await
    }

    /// A commit by the "agent" in its worktree.
    fn agent_commits(worktree: &Worktree, file: &str) -> String {
        std::fs::write(worktree.path().join(file), file).unwrap();
        run(worktree.path(), &["add", "."]);
        run(worktree.path(), &["commit", "--quiet", "-m", file]);

        run(worktree.path(), &["rev-parse", "HEAD"])
    }

    #[test]
    fn a_key_is_a_plain_relative_path_of_safe_segments() {
        for key in ["github.com/owner/repo", "git.example/a_b/c-d.e", "a", &"a/".repeat(99)] {
            assert!(check_key(key.trim_end_matches('/')).is_ok(), "{key}");
        }

        let long = "a".repeat(201);

        for key in [
            "",
            "/github.com/owner/repo",
            "github.com//repo",
            "github.com/owner/",
            "./repo",
            "github.com/../repo",
            "..",
            "github.com/Owner/repo",
            "github.com/owner/repo name",
            "github.com/owner/.git",
            "github.com\\owner",
            "github.com/owner/re:po",
            &long,
        ] {
            assert!(check_key(key).is_err(), "{key:?} was accepted");
        }
    }

    #[test]
    fn only_https_urls_without_credentials_are_cloned_and_file_only_when_the_runner_says_so() {
        for url in [
            "https://github.com/owner/repo",
            "https://git.example:8443/owner/repo.git",
        ] {
            assert!(check_url(url, false).is_ok(), "{url}");
        }

        for url in [
            "http://github.com/owner/repo",
            "ssh://git@github.com/owner/repo",
            "git@github.com:owner/repo.git",
            "ext::sh -c touch% /tmp/x",
            "https://user:pass@github.com/owner/repo",
            "https://token@github.com/owner/repo",
            "https:///owner/repo",
            "https://github.com/owner/repo with space",
            "file:///srv/repo.git",
            "--upload-pack=x",
        ] {
            assert!(check_url(url, false).is_err(), "{url} was accepted");
        }

        assert!(check_url("file:///srv/repo.git", true).is_ok());
        assert!(check_url("ext::sh -c x", true).is_err());
    }

    #[test]
    fn a_file_url_needs_the_runners_opt_in_to_become_a_remote() {
        let forge = Forge::new();
        let clone = clone_of(&forge, "git.example/acme/app", "", false);

        assert!(Remote::new(&clone, &[]).is_err());
        assert!(Remote::new(&clone, &runner_env()).is_ok());
    }

    #[test]
    fn a_token_the_runner_cannot_resolve_fails_naming_the_reference() {
        let forge = Forge::new();
        let clone = clone_of(&forge, "git.example/acme/app", "env://NOPE_TOKEN", true);

        let error = Remote::new(&clone, &runner_env()).unwrap_err();

        assert!(error.contains("env://NOPE_TOKEN"), "{error}");
    }

    #[test]
    fn base64_encodes_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"x-access-token:ghp_abc"), "eC1hY2Nlc3MtdG9rZW46Z2hwX2FiYw==");
    }

    #[test]
    fn the_token_is_scoped_to_the_url_and_hidden_from_debug_output_and_error_text() {
        let forge = Forge::new();
        let remote = Remote::new(
            &clone_of(&forge, "git.example/acme/app", "env://FORGE_TOKEN", true),
            &runner_env(),
        )
        .unwrap();
        let env = remote.network_env();
        let value_of = |name: &str| {
            env.iter()
                .find(|(key, _)| key.as_os_str() == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };

        // The header is in the environment, under the key that names this one URL.
        let keys: Vec<_> = (0..4)
            .filter_map(|n| value_of(&format!("GIT_CONFIG_KEY_{n}")))
            .collect();

        assert!(keys.contains(&format!("http.{}.extraHeader", forge.url())), "{keys:?}");
        assert!(keys.contains(&"credential.helper".to_owned()));
        assert!(keys.contains(&"core.askPass".to_owned()));
        assert_eq!(value_of("GIT_ALLOW_PROTOCOL").as_deref(), Some("https:file"));

        let encoded = base64(format!("x-access-token:{TOKEN}").as_bytes());

        assert!(remote.secrets().contains(&TOKEN.to_owned()));
        assert!(remote.secrets().contains(&encoded));
        assert!(!format!("{remote:?}").contains(TOKEN));
        assert!(!format!("{remote:?}").contains(&encoded));

        let noisy = format!("remote: denied\nAuthorization: Basic {encoded}\nfatal: failed {TOKEN}\nhint: ok");

        assert_eq!(remote.scrub(&noisy), "remote: denied\nhint: ok");
    }

    #[tokio::test]
    async fn a_job_starts_from_the_remotes_base_branch_in_a_bare_clone_that_later_jobs_fetch_again() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let locks = RepoLocks::default();
        let remote = remote(&forge, false);
        let first = run(&forge.checkout, &["rev-parse", "main"]);

        let worktree = add(&remote, &locks, work.path(), 1, "kanban/7").await.unwrap();
        let cache = work.path().join(REPOS).join("git.example/acme/app");

        assert_eq!(worktree.head().await.unwrap(), first);
        assert!(worktree.path().join("a.txt").exists());
        assert_eq!(run(&cache, &["rev-parse", "--is-bare-repository"]), "true");
        assert_eq!(
            worktree.common_dir().canonicalize().unwrap(),
            cache.canonicalize().unwrap()
        );
        assert_eq!(worktree.finish().await, Cleanup::Removed);

        let config = std::fs::read_to_string(cache.join("config")).unwrap();

        // Through git, not the file: the file escapes a Windows path's backslashes.
        assert_eq!(run(&cache, &["config", "--get", "remote.origin.url"]), forge.url());
        assert!(config.contains(FETCH_REFSPEC), "{config}");

        // The remote moves on; the next job, on another branch, starts from the new commit.
        let second = forge.commit("main", "main", "b.txt");
        let next = add(&remote, &locks, work.path(), 2, "kanban/8").await.unwrap();

        assert_eq!(next.head().await.unwrap(), second);
        assert!(next.path().join("b.txt").exists());
        assert_eq!(next.finish().await, Cleanup::Removed);
    }

    #[tokio::test]
    async fn a_branch_the_remote_has_is_worked_on_where_it_was_left() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let tip = forge.commit("kanban/7", "main", "earlier.txt");
        forge.commit("main", "main", "later.txt");

        let worktree = add(
            &remote(&forge, false),
            &RepoLocks::default(),
            work.path(),
            1,
            "kanban/7",
        )
        .await
        .unwrap();

        assert_eq!(worktree.head().await.unwrap(), tip);
        assert!(worktree.path().join("earlier.txt").exists());
        assert!(!worktree.path().join("later.txt").exists());
    }

    #[tokio::test]
    async fn a_base_branch_the_remote_lacks_fails_the_job_naming_it() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let mut clone = clone_of(&forge, "git.example/acme/app", "", false);

        clone.base_branch = "develop".to_owned();

        let remote = Remote::new(&clone, &runner_env()).unwrap();
        let error = add(&remote, &RepoLocks::default(), work.path(), 1, "kanban/7")
            .await
            .unwrap_err();

        assert!(error.contains("develop"), "{error}");
        assert!(error.contains(&forge.url()), "{error}");
    }

    #[tokio::test]
    async fn a_remote_that_cannot_be_fetched_fails_the_job_naming_the_url() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let mut clone = clone_of(&forge, "git.example/acme/app", "", false);

        clone.url = "file:///nonexistent/remote.git".to_owned();

        let remote = Remote::new(&clone, &runner_env()).unwrap();
        let error = add(&remote, &RepoLocks::default(), work.path(), 1, "kanban/7")
            .await
            .unwrap_err();

        assert!(error.contains("cannot fetch file:///nonexistent/remote.git"), "{error}");
    }

    #[tokio::test]
    async fn a_branch_name_git_would_not_take_is_refused_before_it_reaches_a_refspec() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();

        for branch in ["kanban/7:main", "kanban/*", "a..b", "x y", "--detach"] {
            let error = add(&remote(&forge, true), &RepoLocks::default(), work.path(), 1, branch)
                .await
                .unwrap_err();

            assert!(error.contains("refusing"), "{branch}: {error}");
        }
    }

    #[tokio::test]
    async fn a_finished_job_pushes_its_branch_and_a_second_push_changes_nothing() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let remote = remote(&forge, true);

        let worktree = add(&remote, &RepoLocks::default(), work.path(), 1, "kanban/7")
            .await
            .unwrap();

        // Still the base commit, and the remote has no such branch yet: the branch is pushed.
        assert_eq!(forge.branch("kanban/7"), None);
        worktree.push().await.unwrap();
        assert_eq!(forge.branch("kanban/7"), Some(worktree.head().await.unwrap()));

        let head = agent_commits(&worktree, "work.txt");

        worktree.push().await.unwrap();
        assert_eq!(forge.branch("kanban/7"), Some(head.clone()));

        // Nothing new: the remote has it, and the clone knows.
        worktree.push().await.unwrap();
        assert_eq!(forge.branch("kanban/7"), Some(head));
        assert_eq!(forge.branch("main"), Some(run(&forge.checkout, &["rev-parse", "main"])));
    }

    #[tokio::test]
    async fn a_job_that_only_reads_pushes_nothing() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();

        let worktree = add(
            &remote(&forge, false),
            &RepoLocks::default(),
            work.path(),
            1,
            "kanban/7",
        )
        .await
        .unwrap();

        agent_commits(&worktree, "work.txt");
        worktree.push().await.unwrap();

        assert_eq!(forge.branch("kanban/7"), None);
    }

    #[tokio::test]
    async fn a_commit_added_on_the_remote_branch_is_where_the_next_job_starts_and_its_push_fast_forwards() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let locks = RepoLocks::default();
        let remote = remote(&forge, true);

        let first = add(&remote, &locks, work.path(), 1, "kanban/7").await.unwrap();

        agent_commits(&first, "one.txt");
        first.push().await.unwrap();
        assert_eq!(first.finish().await, Cleanup::Removed);

        // A reviewer pushed a fix-up on top of the job's branch.
        run(&forge.checkout, &["fetch", "--quiet", "origin"]);
        let fixup = forge.commit("kanban/7", "origin/kanban/7", "fixup.txt");

        let second = add(&remote, &locks, work.path(), 2, "kanban/7").await.unwrap();
        assert_eq!(second.head().await.unwrap(), fixup);

        let head = agent_commits(&second, "two.txt");
        second.push().await.unwrap();

        assert_eq!(forge.branch("kanban/7"), Some(head));
    }

    #[tokio::test]
    async fn a_remote_branch_that_moved_on_rejects_the_push_and_nothing_is_forced() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let locks = RepoLocks::default();
        let remote = remote(&forge, true);

        let first = add(&remote, &locks, work.path(), 1, "kanban/7").await.unwrap();

        agent_commits(&first, "one.txt");
        first.push().await.unwrap();
        assert_eq!(first.finish().await, Cleanup::Removed);

        // Somebody else rewrote the branch on the remote.
        let theirs = forge.commit("kanban/7", "main", "theirs.txt");

        // This runner still has its own copy of the branch: the rework builds on that, and cannot fast-forward.
        let second = add(&remote, &locks, work.path(), 2, "kanban/7").await.unwrap();

        agent_commits(&second, "two.txt");

        let error = second.push().await.unwrap_err();

        assert!(error.starts_with("pushing kanban/7 to "), "{error}");
        assert!(error.contains(&forge.url()), "{error}");
        assert!(error.contains("failed"), "{error}");
        assert_eq!(forge.branch("kanban/7"), Some(theirs));
    }

    #[tokio::test]
    async fn two_jobs_on_one_repository_at_once_both_get_a_worktree_and_leave_the_clone_sound() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let locks = RepoLocks::default();
        let remote = remote(&forge, false);

        // The clone is not there yet: the first fetch is the race.
        let (one, two) = tokio::join!(
            add(&remote, &locks, work.path(), 1, "kanban/1"),
            add(&remote, &locks, work.path(), 2, "kanban/2"),
        );
        let (one, two) = (one.unwrap(), two.unwrap());

        assert_eq!(one.head().await.unwrap(), two.head().await.unwrap());
        assert_ne!(one.path(), two.path());

        let cache = work.path().join(REPOS).join("git.example/acme/app");

        run(&cache, &["fsck", "--no-progress"]);
        assert_eq!(one.finish().await, Cleanup::Removed);
        assert_eq!(two.finish().await, Cleanup::Removed);
    }

    #[tokio::test]
    async fn the_startup_sweep_removes_a_clean_clone_worktree_and_never_touches_the_clones() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let locks = RepoLocks::default();

        let kept = add(&remote(&forge, false), &locks, work.path(), 1, "kanban/1")
            .await
            .unwrap();
        let path = kept.path().to_owned();

        // An aborted job: dropped, not finished.
        drop(kept);

        let removed = sweep_worktrees(work.path(), &env()).await;

        assert_eq!(removed.len(), 1);
        assert!(removed[0].ends_with(path.file_name().unwrap()));
        assert!(!path.exists());
        assert!(work.path().join(REPOS).join("git.example/acme/app/HEAD").is_file());
        assert_eq!(work.path().join(".no-hooks").read_dir().unwrap().count(), 0);

        // And a sweep with nothing but clones finds no worktree in them.
        assert!(sweep_worktrees(work.path(), &env()).await.is_empty());
    }

    // Unix host paths in the mounts; the Docker runtime on Windows is an open backlog item.

    #[cfg(unix)]
    #[tokio::test]
    async fn a_container_gets_the_bare_clone_read_only_with_the_same_writable_folders() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();

        let worktree = add(
            &remote(&forge, false),
            &RepoLocks::default(),
            work.path(),
            1,
            "kanban/1",
        )
        .await
        .unwrap();
        let mounts = crate::docker::GitMounts::for_worktree(worktree.common_dir(), worktree.admin_dir()).unwrap();
        let args = mounts.mount_args().unwrap();
        let cache = work
            .path()
            .join(REPOS)
            .join("git.example/acme/app")
            .canonicalize()
            .unwrap();
        let mount = |path: &Path, readonly: bool| {
            format!(
                "--mount=type=bind,source={0},target={0}{1}",
                path.display(),
                if readonly { ",readonly" } else { "" }
            )
        };

        assert_eq!(args[0], mount(&cache, true));

        for folder in ["objects", "refs", "logs"] {
            assert!(args.contains(&mount(&cache.join(folder), false)), "{folder}");
        }

        assert!(args.contains(&mount(worktree.admin_dir(), false)));
        assert!(args.contains(&mount(&worktree.admin_dir().join("commondir"), true)));
        // Nothing of the clone's config or HEAD is writable.
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("config") && !arg.ends_with(",readonly"))
        );
    }

    /// A `git` that logs its arguments and the `GIT_CONFIG_*` it was given, then runs the real one.
    #[cfg(unix)]
    fn logging_git(bin: &Path, log: &Path) -> Vars {
        use std::os::unix::fs::PermissionsExt;

        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("git"))
            .find(|candidate| candidate.is_file())
            .unwrap();
        let script = format!(
            "#!/bin/sh\n{{ echo \"ARGS $*\"; env | grep '^GIT_CONFIG'; echo END; }} >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real.display()
        );
        let fake = bin.join("git");

        std::fs::write(&fake, script).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut path = OsString::from(bin);
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());

        vec![("PATH".into(), path)]
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_token_reaches_only_the_fetch_and_the_push_and_only_through_the_environment() {
        let forge = Forge::new();
        let work = TempDir::new().unwrap();
        let bin = TempDir::new().unwrap();
        let log = bin.path().join("calls.log");
        let env = logging_git(bin.path(), &log);

        let remote = Remote::new(
            &clone_of(&forge, "git.example/acme/app", "env://FORGE_TOKEN", true),
            &runner_env(),
        )
        .unwrap();

        let worktree = Worktree::add_clone(&remote, &RepoLocks::default(), work.path(), 1, "kanban/7", &env)
            .await
            .unwrap();

        agent_commits(&worktree, "work.txt");
        worktree.push().await.unwrap();
        assert!(forge.branch("kanban/7").is_some());

        let encoded = base64(format!("x-access-token:{TOKEN}").as_bytes());
        let calls = std::fs::read_to_string(&log).unwrap();
        let mut networked = 0;

        for call in calls.split("END\n").filter(|call| !call.trim().is_empty()) {
            let (args, config) = call.split_once('\n').unwrap_or((call, ""));

            // Never on a command line.
            assert!(!args.contains(TOKEN) && !args.contains(&encoded), "{args}");

            let talks = [" fetch ", " push "].iter().any(|word| args.contains(word));

            if talks {
                networked += 1;
                assert!(
                    config.contains(&format!("Authorization: Basic {encoded}")),
                    "{args}\n{config}"
                );
                assert!(config.contains("http.followRedirects"), "{args}\n{config}");
            } else {
                assert!(config.is_empty(), "{args} got {config}");
            }
        }

        assert_eq!(networked, 2, "{calls}");

        // Nor in the clone or the worktree.
        let cache = work.path().join(REPOS).join("git.example/acme/app");

        for file in [
            cache.join("config"),
            worktree.admin_dir().join("gitdir"),
            worktree.path().join(".git"),
        ] {
            let text = std::fs::read_to_string(&file).unwrap();

            assert!(!text.contains(TOKEN) && !text.contains(&encoded), "{}", file.display());
        }
    }
}
