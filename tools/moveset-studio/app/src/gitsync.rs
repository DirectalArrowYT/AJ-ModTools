//! Pull / Push for a project folder that is its own git repo with a remote. Never forces, never picks a side: a
//! conflicting merge is aborted, leaving the files as they were.

use anyhow::{anyhow, bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// folders Studio generates (game files among them): never committed, whatever the repo's .gitignore says
const GENERATED: &[&str] = &["/build/", "/stage/", "/zen/", "/zen-show/", "/out/", "/gifs/", "/chars/"];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct State {
    /// files changed since the last commit
    pub changed: usize,
    pub ahead: usize,
    pub behind: usize,
    /// why the remote couldn't be checked (ahead / behind are then as last seen)
    pub offline: Option<String>,
}

impl State {
    pub fn text(&self) -> String {
        let mut v = Vec::new();
        if self.changed > 0 {
            v.push(format!("{} changed", self.changed));
        }
        if self.ahead > 0 {
            v.push(format!("{} ahead", self.ahead));
        }
        if self.behind > 0 {
            v.push(format!("{} behind", self.behind));
        }
        if v.is_empty() {
            v.push("up to date".into());
        }
        if self.offline.is_some() {
            v.push("offline".into());
        }
        v.join(", ")
    }
}

pub struct Outcome {
    pub message: String,
    /// the pull changed files: the project has to be read again
    pub changed_files: bool,
}

/// the folder is itself a repo (not a folder inside one) and has a remote
pub fn is_synced(dir: &Path) -> bool {
    !dir.as_os_str().is_empty() && std::fs::read_to_string(dir.join(".git/config")).is_ok_and(|c| c.contains("[remote "))
}

struct Out {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn run(dir: &Path, ssh: Option<&str>, args: &[&str]) -> Result<Out> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(["-c", "core.quotepath=false"]).args(args);
    c.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("LC_ALL", "C").stdin(std::process::Stdio::null());
    if let Some(s) = ssh {
        c.env("GIT_SSH_COMMAND", format!("{s} -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=4"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    let o = c.output().context("git didn't start: is it installed and on PATH?")?;
    Ok(Out { ok: o.status.success(), stdout: String::from_utf8_lossy(&o.stdout).trim_end().to_string(), stderr: String::from_utf8_lossy(&o.stderr).trim().to_string() })
}

struct Repo<'a> {
    dir: &'a Path,
    ssh: String,
    branch: String,
    remote: String,
    /// the branch on the remote
    theirs: String,
}

impl<'a> Repo<'a> {
    fn open(dir: &'a Path) -> Result<Repo<'a>> {
        if !is_synced(dir) {
            bail!("{} isn't a git repo with a remote", dir.display());
        }
        let get = |args: &[&str]| -> Result<Option<String>> {
            let o = run(dir, None, args)?;
            Ok((o.ok && !o.stdout.is_empty()).then_some(o.stdout))
        };
        let Some(branch) = get(&["symbolic-ref", "--short", "-q", "HEAD"])? else {
            let o = run(dir, None, &["status"])?;
            if !o.ok {
                bail!("git can't read this folder: {}", o.stderr);
            }
            bail!("the project repo isn't on a branch (detached HEAD): check out a branch, then try again");
        };
        let remote = match get(&["config", &format!("branch.{branch}.remote")])? {
            Some(r) => r,
            None => get(&["remote"])?.and_then(|r| r.lines().next().map(String::from)).context("the project repo has no remote")?,
        };
        let theirs = get(&["config", &format!("branch.{branch}.merge")])?.map(|m| m.trim_start_matches("refs/heads/").to_string()).unwrap_or_else(|| branch.clone());
        // the ssh program the repo is set up with
        let ssh = match std::env::var("GIT_SSH_COMMAND").ok().filter(|s| !s.is_empty()) {
            Some(s) => s,
            None => get(&["config", "core.sshCommand"])?.unwrap_or_else(|| "ssh".into()),
        };
        Ok(Repo { dir, ssh, branch, remote, theirs })
    }

    fn git(&self, args: &[&str]) -> Result<Out> {
        run(self.dir, Some(&self.ssh), args)
    }

    /// stdout of a command that has to work
    fn must(&self, what: &str, args: &[&str]) -> Result<String> {
        let o = self.git(args)?;
        if !o.ok {
            bail!("{what} failed:\n{}", if o.stderr.is_empty() { &o.stdout } else { &o.stderr });
        }
        Ok(o.stdout)
    }

    fn tracking(&self) -> String {
        format!("refs/remotes/{}/{}", self.remote, self.theirs)
    }

    fn fetch(&self) -> Result<()> {
        let o = self.git(&["fetch", "--quiet", &self.remote])?;
        if !o.ok {
            bail!("couldn't reach \"{}\" (network, VPN or SSH key?). Nothing was sent or received.\n{}", self.remote, o.stderr);
        }
        Ok(())
    }

    fn changed(&self) -> Result<usize> {
        Ok(self.must("git status", &["status", "--porcelain", "--untracked-files=all"])?.lines().filter(|l| !l.is_empty()).count())
    }

    /// (ahead, behind) of the remote branch as last fetched
    fn ahead_behind(&self) -> Result<(usize, usize)> {
        if !self.git(&["rev-parse", "-q", "--verify", "HEAD"])?.ok {
            return Ok((0, 0));
        }
        let t = self.tracking();
        if !self.git(&["rev-parse", "-q", "--verify", &t])?.ok {
            let n = self.must("git rev-list", &["rev-list", "--count", "HEAD"])?;
            return Ok((n.parse().unwrap_or(0), 0));
        }
        let s = self.must("git rev-list", &["rev-list", "--left-right", "--count", &format!("HEAD...{t}")])?;
        let mut it = s.split_whitespace().map(|x| x.parse().unwrap_or(0));
        Ok((it.next().unwrap_or(0), it.next().unwrap_or(0)))
    }

    /// keep what Studio generates out of commits (this clone only)
    fn exclude_generated(&self) -> Result<()> {
        let p = self.dir.join(".git/info/exclude");
        let mut t = std::fs::read_to_string(&p).unwrap_or_default();
        let missing: Vec<&&str> = GENERATED.iter().filter(|g| !t.lines().any(|l| l == **g)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        if !t.is_empty() && !t.ends_with('\n') {
            t.push('\n');
        }
        for g in missing {
            t.push_str(g);
            t.push('\n');
        }
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, t)?;
        Ok(())
    }

    /// commit every change; how many files that was
    fn commit_all(&self, name: &str) -> Result<usize> {
        if self.git(&["rev-parse", "-q", "--verify", "MERGE_HEAD"])?.ok || self.dir.join(".git/rebase-merge").exists() || self.dir.join(".git/rebase-apply").exists() {
            bail!("a merge or rebase is already under way in {}: finish or abort it with git first", self.dir.display());
        }
        for key in ["user.name", "user.email"] {
            if self.git(&["config", key])?.stdout.trim().is_empty() {
                bail!("git has no {key} set on this computer, so nothing was committed, sent or received. Set it once in a terminal:\n\ngit config --global user.name \"Your Name\"\ngit config --global user.email \"you@example.com\"");
            }
        }
        self.exclude_generated()?;
        let n = self.changed()?;
        if n > 0 {
            self.must("git add", &["add", "-A"])?;
            self.must("git commit", &["commit", "--quiet", "-m", &format!("{name}: changes from {}", computer())])?;
        }
        Ok(n)
    }

    /// bring in the remote's commits (commit first); true when files changed. A conflict leaves everything as it was
    fn merge(&self) -> Result<bool> {
        let (_, behind) = self.ahead_behind()?;
        if behind == 0 {
            return Ok(false);
        }
        let before = self.must("git rev-parse", &["rev-parse", "HEAD^{tree}"])?;
        let t = self.tracking();
        let o = self.git(&["merge", "--no-edit", "--no-overwrite-ignore", &t])?;
        if !o.ok {
            let files = self.git(&["diff", "--name-only", "--diff-filter=U"])?.stdout;
            if self.git(&["rev-parse", "-q", "--verify", "MERGE_HEAD"])?.ok {
                self.must("undoing the merge (git merge --abort)", &["merge", "--abort"])?;
            }
            if files.is_empty() {
                bail!("the merge failed, and nothing was changed:\n{}\n{}", o.stderr, o.stdout);
            }
            bail!(
                "both computers changed the same lines, so nothing was merged and your files are as they were. These differ:\n\n{files}\n\n\
                 Your changes are committed here; the other computer's are on \"{}\". Someone has to merge them with git by hand (or an agent can, if you ask).",
                self.remote
            );
        }
        Ok(self.must("git rev-parse", &["rev-parse", "HEAD^{tree}"])? != before)
    }
}

fn computer() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "another computer".into())
}

pub fn state(dir: &Path, fetch: bool) -> Result<State> {
    let r = Repo::open(dir)?;
    r.exclude_generated()?;
    let offline = if fetch { r.fetch().err().map(|e| e.to_string()) } else { None };
    let (ahead, behind) = r.ahead_behind()?;
    Ok(State { changed: r.changed()?, ahead, behind, offline })
}

/// commit what's here, then merge in the remote's commits
pub fn pull(dir: &Path, name: &str) -> Result<Outcome> {
    let r = Repo::open(dir)?;
    let mine = r.commit_all(name)?;
    r.fetch()?;
    let (_, behind) = r.ahead_behind()?;
    let changed_files = r.merge()?;
    let mut message = if behind == 0 { "Pull: nothing new".to_string() } else { format!("Pulled {behind} commit{}", if behind == 1 { "" } else { "s" }) };
    if mine > 0 {
        message += &format!(" (committed {mine} changed file{} here first; Push sends them)", if mine == 1 { "" } else { "s" });
    }
    Ok(Outcome { message, changed_files })
}

/// commit what's here, merge in anything newer, send
pub fn push(dir: &Path, name: &str) -> Result<Outcome> {
    let r = Repo::open(dir)?;
    r.commit_all(name)?;
    r.fetch()?;
    let changed_files = r.merge()?;
    let (ahead, _) = r.ahead_behind()?;
    if ahead == 0 {
        return Ok(Outcome { message: "Push: nothing to send".into(), changed_files });
    }
    let dest = format!("HEAD:refs/heads/{}", r.theirs);
    let o = r.git(&["push", "--quiet", "--set-upstream", &r.remote, &dest])?;
    if !o.ok {
        let e = anyhow!("push to \"{}\" failed (branch {}):\n{}", r.remote, r.branch, o.stderr);
        if o.stderr.contains("[rejected]") || o.stderr.contains("non-fast-forward") || o.stderr.contains("fetch first") {
            return Err(e.context("the other computer pushed in the meantime: press Push again"));
        }
        return Err(e);
    }
    let pulled = if changed_files { " after pulling the newer changes" } else { "" };
    Ok(Outcome { message: format!("Pushed {ahead} commit{}{pulled}", if ahead == 1 { "" } else { "s" }), changed_files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn git(dir: &Path, args: &[&str]) {
        let o = run(dir, None, args).unwrap();
        assert!(o.ok, "git {args:?}: {}", o.stderr);
    }

    fn write(dir: &Path, f: &str, t: &str) {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }

    fn read(dir: &Path, f: &str) -> String {
        std::fs::read_to_string(dir.join(f)).unwrap()
    }

    /// a bare remote and two clones of it
    fn pair(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("ms-gitsync-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bare, a, b) = (root.join("bare.git"), root.join("a"), root.join("b"));
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        let clone = |d: &Path| {
            git(&root, &["clone", "-q", "-c", "core.autocrlf=false", bare.to_str().unwrap(), d.to_str().unwrap()]);
            git(d, &["config", "user.name", "Tester"]);
            git(d, &["config", "user.email", "t@example.invalid"]);
        };
        clone(&a);
        git(&a, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        write(&a, "edits.txt", "one\ntwo\nthree\n");
        push(&a, "P").unwrap();
        clone(&b);
        (root, a, b)
    }

    #[test]
    fn push_and_pull_move_changes_and_leave_generated_files() {
        let (root, a, b) = pair("flow");
        write(&a, "montages.txt", "row\n");
        write(&a, "stage/Pl1/x.json", "game");
        write(&a, "zen/y.uasset", "game");
        assert_eq!(state(&a, true).unwrap(), State { changed: 1, ..State::default() });
        assert!(!push(&a, "P").unwrap().changed_files);
        assert_eq!(state(&b, true).unwrap().behind, 1);
        assert!(pull(&b, "P").unwrap().changed_files);
        assert_eq!(read(&b, "montages.txt"), "row\n");
        assert!(!b.join("stage").exists() && !b.join("zen").exists());
        // both changed different files: push pulls first
        write(&a, "aura.txt", "a\n");
        push(&a, "P").unwrap();
        write(&b, "timing.txt", "b\n");
        let o = push(&b, "P").unwrap();
        assert!(o.changed_files, "{}", o.message);
        assert_eq!(read(&b, "aura.txt"), "a\n");
        assert!(pull(&a, "P").unwrap().changed_files);
        assert_eq!(read(&a, "timing.txt"), "b\n");
        assert_eq!(state(&a, true).unwrap(), State::default());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_conflict_changes_nothing() {
        let (root, a, b) = pair("conflict");
        write(&a, "edits.txt", "one\nA\nthree\n");
        push(&a, "P").unwrap();
        write(&b, "edits.txt", "one\nB\nthree\n");
        for f in [pull, push] {
            let e = f(&b, "P").err().expect("conflict").to_string();
            assert!(e.contains("edits.txt"), "{e}");
            assert_eq!(read(&b, "edits.txt"), "one\nB\nthree\n");
            let s = state(&b, true).unwrap();
            assert_eq!((s.changed, s.ahead, s.behind), (0, 1, 1));
        }
        assert!(!b.join(".git/MERGE_HEAD").exists());
        // the remote still has the first computer's version
        assert!(!pull(&a, "P").unwrap().changed_files);
        assert_eq!(read(&a, "edits.txt"), "one\nA\nthree\n");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn no_identity_or_no_remote_is_said() {
        let (root, a, _) = pair("ident");
        git(&a, &["config", "user.email", ""]);
        write(&a, "edits.txt", "x\n");
        let e = push(&a, "P").err().unwrap().to_string();
        assert!(e.contains("user.email"), "{e}");
        assert_eq!(state(&a, false).unwrap().changed, 1);
        git(&a, &["remote", "remove", "origin"]);
        assert!(!is_synced(&a));
        assert!(!is_synced(&a.join("sub")));
        let _ = std::fs::remove_dir_all(root);
    }
}
