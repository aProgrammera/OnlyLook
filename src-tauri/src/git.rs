use crate::files::{is_binary, text_from_buffer, HIDDEN_DIRS};
use crate::lang::language_for_path;
use crate::types::{
    FileContent, GitBlameLine, GitBranch, GitChangedFile, GitCommit, GitCommitDetail, GitDiff,
    GitLogOptions, GitLogResult, GitRef, GitStatus, GitStatusFile, GitTag, RepoInfo,
};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_TEXT: usize = 3 * 1024 * 1024;
const GIT_WAIT: Duration = Duration::from_secs(60);

fn git_timeout(limit: Duration) -> String {
    format!("Git 超过 {} 秒没有返回", limit.as_secs().max(1))
}

fn wait_git(child: &mut std::process::Child, limit: Duration) -> Result<std::process::ExitStatus, String> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(git_timeout(limit));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn read_pipe<R: Read + Send + 'static>(pipe: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut pipe = pipe;
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        buffer
    })
}

fn git_bin() -> String {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            // mingw64 里是 git 本体。cmd\git.exe 是包装器，会再拉起一个控制台窗口。
            r"C:\Program Files\Git\mingw64\bin\git.exe",
            r"C:\Program Files\Git\bin\git.exe",
            r"C:\Program Files\Git\cmd\git.exe",
        ]
    } else {
        &["/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git"]
    };
    for candidate in candidates {
        if Path::new(candidate).exists() {
            return (*candidate).to_string();
        }
    }
    "git".to_string()
}

fn command(root: &Path) -> Command {
    let mut command = Command::new(git_bin());
    crate::process::quiet(&mut command);
    command
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .env("LC_ALL", "en_US.UTF-8")
        .args([
            "-c",
            "core.quotepath=false",
            "-c",
            "color.ui=false",
            "--no-optional-locks",
        ]);
    command
}

pub fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut child = command(root)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let stdout = read_pipe(child.stdout.take().ok_or("无法读取 Git 输出")?);
    let stderr = read_pipe(child.stderr.take().ok_or("无法读取 Git 错误")?);
    let status = match wait_git(&mut child, GIT_WAIT) {
        Ok(status) => status,
        Err(error) => {
            let _ = stdout.join();
            let _ = stderr.join();
            return Err(error);
        }
    };
    let output = stdout.join().unwrap_or_default();
    let error = stderr.join().unwrap_or_default();
    if status.success() {
        Ok(String::from_utf8_lossy(&output).into_owned())
    } else {
        let message = String::from_utf8_lossy(&error).trim().to_string();
        Err(if message.is_empty() {
            "Git 失败".into()
        } else {
            message
        })
    }
}

/// 读到 cap+1 字节就停，同时给整个进程一个截止时间。stderr 另开线程读，避免管道写满把进程堵住。
fn capped_output(mut child: std::process::Child, cap: usize, limit: Duration) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let stdout = child.stdout.take().ok_or("无法读取输出")?;
    let stderr = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buffer = Vec::new();
        let _ = stdout.by_ref().take(cap as u64 + 1).read_to_end(&mut buffer);
        buffer
    });
    let stderr_thread = stderr.map(read_pipe);
    let started = Instant::now();
    while !stdout_thread.is_finished() {
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_thread.join();
            if let Some(handle) = stderr_thread {
                let _ = handle.join();
            }
            return Err(git_timeout(limit));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let buffer = stdout_thread.join().unwrap_or_default();
    if buffer.len() > cap {
        let _ = child.kill();
        let _ = child.wait();
        if let Some(handle) = stderr_thread {
            let _ = handle.join();
        }
        return Ok(buffer);
    }
    let status = wait_git(&mut child, limit.saturating_sub(started.elapsed()))?;
    let error = stderr_thread
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if status.success() {
        Ok(buffer)
    } else {
        let message = String::from_utf8_lossy(&error).trim().to_string();
        Err(if message.is_empty() {
            "Git 失败".into()
        } else {
            message
        })
    }
}

fn run_git_capped(root: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>, String> {
    let child = command(root)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    capped_output(child, cap, GIT_WAIT)
}

pub fn is_git_repo(path: &Path) -> bool {
    run_git(path, &["rev-parse", "--is-inside-work-tree"])
        .map(|value| value.trim() == "true")
        .unwrap_or(false)
}

pub fn discover_repo_roots(workspace_root: &Path) -> Vec<PathBuf> {
    if is_git_repo(workspace_root) {
        if let Ok(value) = run_git(workspace_root, &["rev-parse", "--show-toplevel"]) {
            let top = value.trim();
            if !top.is_empty() {
                return vec![PathBuf::from(top)];
            }
        }
        return vec![workspace_root.to_path_buf()];
    }
    let mut found = Vec::new();
    fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        if depth > 4 || found.len() >= 40 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut dirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ".git" {
                found.push(dir.to_path_buf());
                return;
            }
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
                && !name.starts_with('.')
                && !HIDDEN_DIRS.contains(&name.as_str())
            {
                dirs.push(entry.path());
            }
        }
        dirs.sort();
        for child in dirs {
            walk(&child, depth + 1, found);
        }
    }
    walk(workspace_root, 0, &mut found);
    found.sort();
    found
}

fn repo_relative(workspace_root: &Path, root: &Path) -> String {
    root.strip_prefix(workspace_root)
        .unwrap_or(root)
        .to_string_lossy()
        .replace('\\', "/")
}

fn repo_name(rel: &str, root: &Path) -> String {
    if !rel.is_empty() && !rel.starts_with("..") {
        rel.to_string()
    } else {
        root.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("repository")
            .to_string()
    }
}

/// 一次 `git status` 同时产出仓库信息和完整状态，避免前端打开工作区后再跑一遍。
pub fn get_repo_snapshot(workspace_root: &Path) -> (Vec<RepoInfo>, Vec<GitStatus>) {
    let mut infos = Vec::new();
    let mut statuses = Vec::new();
    for root in discover_repo_roots(workspace_root) {
        let rel = repo_relative(workspace_root, &root);
        match get_status(&root) {
            Ok(status) => {
                infos.push(RepoInfo {
                    root: root.to_string_lossy().to_string(),
                    rel_path: rel.clone(),
                    name: repo_name(&rel, &root),
                    branch: status.branch.clone(),
                    detached: status.detached,
                    head: status.head.clone(),
                    upstream: status.upstream.clone(),
                    ahead: status.ahead,
                    behind: status.behind,
                    change_count: status.files.len(),
                });
                statuses.push(status);
            }
            Err(_) => infos.push(RepoInfo {
                root: root.to_string_lossy().to_string(),
                rel_path: rel.clone(),
                name: repo_name(&rel, &root),
                branch: None,
                detached: false,
                head: None,
                upstream: None,
                ahead: 0,
                behind: 0,
                change_count: 0,
            }),
        }
    }
    (infos, statuses)
}

pub fn get_status(root: &Path) -> Result<GitStatus, String> {
    let output = run_git(
        root,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
        ],
    )?;
    Ok(parse_status(&output, root))
}

pub fn parse_status(output: &str, root: &Path) -> GitStatus {
    let bytes = output.as_bytes();
    let mut i = 0usize;
    let mut headers = Vec::new();
    let mut records: Vec<(String, Option<String>)> = Vec::new();
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let nul = output[i..].find('\0').map(|offset| i + offset);
            match nul {
                Some(nul) => {
                    headers.push(output[i..nul].to_string());
                    i = nul + 1;
                }
                None => {
                    headers.push(output[i..].to_string());
                    break;
                }
            }
            continue;
        }
        if bytes[i] == 0 {
            i += 1;
            continue;
        }
        let nul = output[i..].find('\0').map(|offset| i + offset);
        let record = match nul {
            Some(nul) => {
                let value = output[i..nul].to_string();
                i = nul + 1;
                value
            }
            None => {
                let value = output[i..].to_string();
                i = bytes.len();
                value
            }
        };
        if record.is_empty() {
            continue;
        }
        if record.starts_with("2 ") {
            let orig_nul = output[i..].find('\0').map(|offset| i + offset);
            let orig = match orig_nul {
                Some(orig_nul) => {
                    let value = output[i..orig_nul].to_string();
                    i = orig_nul + 1;
                    Some(value)
                }
                None => None,
            };
            records.push((record, orig));
        } else {
            records.push((record, None));
        }
    }

    let mut branch = None;
    let mut detached = false;
    let mut head = None;
    let mut upstream = None;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    for header in headers {
        if let Some(value) = header.strip_prefix("# branch.oid ") {
            let value = value.trim();
            head = if value == "(initial)" { None } else { Some(value.to_string()) };
        } else if let Some(value) = header.strip_prefix("# branch.head ") {
            let value = value.trim();
            if value == "(detached)" {
                detached = true;
            } else {
                branch = Some(value.to_string());
            }
        } else if let Some(value) = header.strip_prefix("# branch.upstream ") {
            upstream = Some(value.trim().to_string());
        } else if let Some(value) = header.strip_prefix("# branch.ab ") {
            let mut parts = value.split_whitespace();
            if let Some(plus) = parts.next() {
                ahead = plus.trim_start_matches('+').parse().unwrap_or(0);
            }
            if let Some(minus) = parts.next() {
                behind = minus.trim_start_matches('-').parse().unwrap_or(0);
            }
        }
    }

    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    let mut untracked = Vec::new();
    let mut conflicted = Vec::new();
    for (record, orig_path) in records {
        if let Some(path) = record.strip_prefix("? ") {
            untracked.push(GitStatusFile {
                path: path.to_string(),
                orig_path: None,
                index_status: "?".into(),
                work_status: "?".into(),
                status: "U".into(),
                kind: "untracked".into(),
            });
            continue;
        }
        if record.starts_with("! ") {
            continue;
        }
        if record.starts_with("u ") {
            let parts: Vec<&str> = record.split(' ').collect();
            let path = parts.get(10..).map(|slice| slice.join(" ")).unwrap_or_default();
            let xy = parts.get(1).copied().unwrap_or("UU");
            conflicted.push(GitStatusFile {
                path,
                orig_path: None,
                index_status: xy.chars().next().map(|ch| ch.to_string()).unwrap_or_default(),
                work_status: xy.chars().nth(1).map(|ch| ch.to_string()).unwrap_or_default(),
                status: "!".into(),
                kind: "conflicted".into(),
            });
            continue;
        }
        if record.starts_with("1 ") || record.starts_with("2 ") {
            let is_rename = record.starts_with("2 ");
            let parts: Vec<&str> = record.split(' ').collect();
            let xy = parts.get(1).copied().unwrap_or("..");
            let start = if is_rename { 9 } else { 8 };
            let path = parts.get(start..).map(|slice| slice.join(" ")).unwrap_or_default();
            let index_status = xy.chars().next().filter(|ch| *ch != '.').map(|ch| ch.to_string()).unwrap_or_default();
            let work_status = xy.chars().nth(1).filter(|ch| *ch != '.').map(|ch| ch.to_string()).unwrap_or_default();
            if !index_status.is_empty() {
                staged.push(GitStatusFile {
                    path: path.clone(),
                    orig_path: if is_rename { orig_path.clone() } else { None },
                    index_status: index_status.clone(),
                    work_status: work_status.clone(),
                    status: index_status.clone(),
                    kind: "staged".into(),
                });
            }
            if !work_status.is_empty() {
                unstaged.push(GitStatusFile {
                    path,
                    orig_path: if is_rename { orig_path } else { None },
                    index_status,
                    work_status: work_status.clone(),
                    status: work_status,
                    kind: "unstaged".into(),
                });
            }
        }
    }

    let files = staged
        .iter()
        .chain(unstaged.iter())
        .chain(untracked.iter())
        .chain(conflicted.iter())
        .cloned()
        .collect::<Vec<_>>();
    let clean = files.is_empty();
    GitStatus {
        root: root.to_string_lossy().to_string(),
        branch,
        detached,
        head,
        upstream,
        ahead,
        behind,
        files,
        staged,
        unstaged,
        untracked,
        conflicted,
        clean,
    }
}

fn parse_refs(decorations: &str) -> Vec<GitRef> {
    let mut refs = Vec::new();
    for raw in decorations.split(',') {
        let name = raw.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(branch) = name.strip_prefix("HEAD -> ") {
            refs.push(GitRef {
                name: branch.to_string(),
                r#type: "branch".into(),
                current: Some(true),
            });
            refs.push(GitRef {
                name: "HEAD".into(),
                r#type: "head".into(),
                current: None,
            });
        } else if name == "HEAD" {
            refs.push(GitRef {
                name: "HEAD".into(),
                r#type: "head".into(),
                current: None,
            });
        } else if let Some(tag) = name.strip_prefix("tag: ") {
            refs.push(GitRef {
                name: tag.to_string(),
                r#type: "tag".into(),
                current: None,
            });
        } else if let Some(branch) = name.strip_prefix("refs/heads/") {
            refs.push(GitRef {
                name: branch.to_string(),
                r#type: "branch".into(),
                current: None,
            });
        } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
            refs.push(GitRef {
                name: remote.to_string(),
                r#type: "remote".into(),
                current: None,
            });
        } else if let Some(tag) = name.strip_prefix("refs/tags/") {
            refs.push(GitRef {
                name: tag.to_string(),
                r#type: "tag".into(),
                current: None,
            });
        } else if name.starts_with("origin/") || name.starts_with("upstream/") || name.starts_with("fork/") {
            refs.push(GitRef {
                name: name.to_string(),
                r#type: "remote".into(),
                current: None,
            });
        } else {
            refs.push(GitRef {
                name: name.to_string(),
                r#type: "branch".into(),
                current: None,
            });
        }
    }
    refs
}

pub fn parse_log(output: &str) -> Vec<GitCommit> {
    let mut commits = Vec::new();
    for raw in output.split('\x1e') {
        let record = raw.trim_matches('\n');
        if record.is_empty() {
            continue;
        }
        let fields: Vec<&str> = record.split('\x00').collect();
        if fields.len() < 8 {
            continue;
        }
        commits.push(GitCommit {
            hash: fields[0].to_string(),
            short_hash: fields[1].to_string(),
            parents: fields[2].split(' ').filter(|value| !value.is_empty()).map(|value| value.to_string()).collect(),
            author: fields[3].to_string(),
            author_email: fields[4].to_string(),
            date: fields[5].to_string(),
            subject: fields[6].to_string(),
            refs: parse_refs(fields[7]),
        });
    }
    commits
}

pub fn get_log(options: &GitLogOptions) -> Result<GitLogResult, String> {
    let root = Path::new(&options.repo_root);
    let limit = options.limit.clamp(1, 2000);
    let mut args: Vec<String> = vec![
        "log".into(),
        "--topo-order".into(),
        "--decorate=short".into(),
        format!("--max-count={}", limit + 1),
        "--pretty=format:%H%x00%h%x00%P%x00%an%x00%ae%x00%aI%x00%s%x00%D%x1e".into(),
    ];
    if options.skip > 0 {
        args.push(format!("--skip={}", options.skip));
    }
    if !options.search.is_empty() {
        args.push("-i".into());
        args.push("-F".into());
        args.push(format!("--grep={}", options.search));
    }
    if let (Some(file), Some(line)) = (&options.file, options.line) {
        // 只回溯这一段：-L 自带 blame 追踪，且不能与 --follow 同用。
        let start = line.max(1);
        let end = options.end_line.unwrap_or(start).max(start);
        args.push("-s".into());
        args.push(format!("-L{start},{end}:{file}"));
    } else if let Some(file) = &options.file {
        args.push("--follow".into());
        args.push("--".into());
        args.push(file.clone());
    } else if options.all {
        args.push("--all".into());
    } else if let Some(scope) = &options.scope {
        args.push(scope.clone());
    }
    let arg_refs: Vec<&str> = args.iter().map(|value| value.as_str()).collect();
    let output = match run_git(root, &arg_refs) {
        Ok(output) => output,
        // 行号越界或文件在该提交里不存在时，git -L 会整体失败；行历史退化为空结果。
        Err(_) if options.line.is_some() => String::new(),
        Err(error) => return Err(error),
    };
    let mut commits = parse_log(&output);
    if options.line.is_some() {
        let mut seen = std::collections::HashSet::new();
        commits.retain(|commit| seen.insert(commit.hash.clone()));
    }
    let has_more = commits.len() > limit;
    commits.truncate(limit);
    Ok(GitLogResult { commits, has_more })
}

fn parse_name_status(output: &str) -> Vec<(String, String, Option<String>)> {
    let tokens: Vec<&str> = output.split('\0').collect();
    let mut entries = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let status = tokens[i];
        i += 1;
        if status.is_empty() {
            continue;
        }
        if status.starts_with('R') || status.starts_with('C') {
            let orig = tokens.get(i).copied().unwrap_or("");
            let path = tokens.get(i + 1).copied().unwrap_or("");
            i += 2;
            if !path.is_empty() {
                entries.push((status[..1].to_string(), path.to_string(), Some(orig.to_string())));
            }
        } else {
            let path = tokens.get(i).copied().unwrap_or("");
            i += 1;
            if !path.is_empty() {
                entries.push((status[..1].to_string(), path.to_string(), None));
            }
        }
    }
    entries
}

fn parse_numstat(output: &str) -> Vec<(u32, u32, bool)> {
    let mut entries = Vec::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        let binary = parts[0] == "-" || parts[1] == "-";
        entries.push((
            if binary { 0 } else { parts[0].parse().unwrap_or(0) },
            if binary { 0 } else { parts[1].parse().unwrap_or(0) },
            binary,
        ));
    }
    entries
}

pub fn get_commit(root: &Path, hash: &str) -> Result<GitCommitDetail, String> {
    let output = run_git(
        root,
        &[
            "show",
            "-s",
            "--format=%H%x00%h%x00%P%x00%an%x00%ae%x00%aI%x00%cn%x00%ce%x00%cI%x00%B",
            hash,
        ],
    )?;
    let fields: Vec<&str> = output.split('\x00').collect();
    if fields.len() < 10 {
        return Err("git show 的输出不符合预期".into());
    }
    let message = fields[9..].join("\x00");
    let parents: Vec<String> = fields[2]
        .split(' ')
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .collect();
    let is_merge = parents.len() > 1;
    let is_root = parents.is_empty();
    let parent = parents.first().cloned();
    let name_status = if let Some(parent) = &parent {
        run_git(
            root,
            &["diff-tree", "-r", "-z", "-M", "--name-status", parent, hash],
        )?
    } else {
        run_git(
            root,
            &[
                "diff-tree",
                "--root",
                "--no-commit-id",
                "-r",
                "-z",
                "-M",
                "--name-status",
                hash,
            ],
        )?
    };
    let entries = parse_name_status(&name_status);
    let numstat = if let Some(parent) = &parent {
        run_git(root, &["diff", "--numstat", parent, hash]).unwrap_or_default()
    } else {
        run_git(
            root,
            &["diff-tree", "--root", "--no-commit-id", "-r", "--numstat", hash],
        )
        .unwrap_or_default()
    };
    let stats = parse_numstat(&numstat);
    let files: Vec<GitChangedFile> = entries
        .into_iter()
        .enumerate()
        .map(|(index, (status, path, orig_path))| {
            let stat = stats.get(index);
            GitChangedFile {
                path,
                orig_path,
                status,
                additions: stat.map(|value| value.0).unwrap_or(0),
                deletions: stat.map(|value| value.1).unwrap_or(0),
                binary: stat.map(|value| value.2).unwrap_or(false),
            }
        })
        .collect();
    let insertions = files.iter().map(|file| file.additions).sum();
    let deletions = files.iter().map(|file| file.deletions).sum();
    let first_line_end = message.find('\n');
    let subject = first_line_end
        .map(|index| message[..index].trim().to_string())
        .unwrap_or_else(|| message.trim().to_string());
    let body = first_line_end
        .map(|index| message[index + 1..].trim().to_string())
        .unwrap_or_default();
    Ok(GitCommitDetail {
        hash: fields[0].to_string(),
        short_hash: fields[1].to_string(),
        parents,
        author: fields[3].to_string(),
        author_email: fields[4].to_string(),
        date: fields[5].to_string(),
        subject,
        refs: Vec::new(),
        body,
        committer: fields[6].to_string(),
        committer_email: fields[7].to_string(),
        committer_date: fields[8].to_string(),
        files,
        insertions,
        deletions,
        is_merge,
        is_root,
    })
}

struct ShownFile {
    content: String,
    binary: bool,
    truncated: bool,
    size: u64,
}

fn empty_shown() -> ShownFile {
    ShownFile {
        content: String::new(),
        binary: false,
        truncated: false,
        size: 0,
    }
}

fn show_file(root: &Path, reference: &str, path: &str) -> Result<ShownFile, String> {
    let spec = if reference.is_empty() {
        format!(":{path}")
    } else {
        format!("{reference}:{path}")
    };
    let buffer = run_git_capped(root, &["show", &spec], MAX_TEXT)?;
    let truncated = buffer.len() > MAX_TEXT;
    let binary = is_binary(&buffer[..buffer.len().min(8000)]);
    let slice = &buffer[..buffer.len().min(MAX_TEXT)];
    let size = if truncated {
        run_git(root, &["cat-file", "-s", &spec])
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(MAX_TEXT as u64)
    } else {
        buffer.len() as u64
    };
    Ok(ShownFile {
        content: if binary {
            String::new()
        } else {
            text_from_buffer(slice)
        },
        binary,
        truncated,
        size,
    })
}

fn read_working(root: &Path, path: &str) -> ShownFile {
    use std::io::Read;
    let absolute = root.join(path);
    let size = fs::metadata(&absolute).map(|meta| meta.len()).unwrap_or(0);
    let mut buffer = Vec::new();
    let read = fs::File::open(&absolute)
        .and_then(|file| file.take(MAX_TEXT as u64 + 1).read_to_end(&mut buffer));
    if read.is_err() {
        return ShownFile {
            content: String::new(),
            binary: false,
            truncated: false,
            size: 0,
        };
    }
    let truncated = buffer.len() > MAX_TEXT;
    buffer.truncate(MAX_TEXT);
    let binary = is_binary(&buffer[..buffer.len().min(8000)]);
    ShownFile {
        content: if binary {
            String::new()
        } else {
            text_from_buffer(&buffer)
        },
        binary,
        truncated,
        size,
    }
}

fn numstat_for(root: &Path, args: &[&str]) -> (u32, u32) {
    let mut full = vec!["diff", "--numstat"];
    full.extend_from_slice(args);
    run_git(root, &full)
        .ok()
        .and_then(|output| parse_numstat(&output).first().copied())
        .map(|(additions, deletions, _)| (additions, deletions))
        .unwrap_or((0, 0))
}

pub fn get_working_diff(
    root: &Path,
    path: &str,
    staged: bool,
    orig_path: Option<&str>,
    status: Option<&str>,
) -> Result<GitDiff, String> {
    let old_path = orig_path.unwrap_or(path);
    let (old_ref, new_ref) = if staged { ("HEAD", "") } else { ("", "WORKTREE") };
    let old_file = show_file(root, old_ref, old_path).unwrap_or_else(|_| empty_shown());
    let new_file = if new_ref == "WORKTREE" {
        read_working(root, path)
    } else {
        show_file(root, new_ref, path).unwrap_or_else(|_| empty_shown())
    };
    let binary = old_file.binary || new_file.binary;
    let (mut additions, mut deletions) = if staged {
        numstat_for(root, &["--cached", "--", path])
    } else {
        numstat_for(root, &["--", path])
    };
    if !staged && status == Some("U") && !binary {
        additions = new_file.content.lines().count() as u32;
        deletions = 0;
    }
    Ok(GitDiff {
        path: path.to_string(),
        orig_path: orig_path.map(|value| value.to_string()),
        old_content: old_file.content,
        new_content: new_file.content,
        language: language_for_path(path),
        binary,
        truncated: old_file.truncated || new_file.truncated,
        additions,
        deletions,
        status: status.unwrap_or("M").to_string(),
        old_label: if staged { "HEAD" } else { "Index" }.to_string(),
        new_label: if staged { "Index" } else { "Working Tree" }.to_string(),
        mode: if staged { "staged" } else { "working" }.to_string(),
        revision: None,
    })
}

pub fn get_commit_diff(
    root: &Path,
    hash: &str,
    path: &str,
    orig_path: Option<&str>,
    status: Option<&str>,
) -> Result<GitDiff, String> {
    let parent_output = run_git(root, &["show", "-s", "--format=%P", hash])?;
    let parent = parent_output.split_whitespace().next().map(|value| value.to_string());
    let old_path = orig_path.unwrap_or(path);
    let old_file = parent
        .as_ref()
        .map(|parent| show_file(root, parent, old_path).unwrap_or_else(|_| empty_shown()))
        .unwrap_or_else(empty_shown);
    let new_file = show_file(root, hash, path).unwrap_or_else(|_| empty_shown());
    let binary = old_file.binary || new_file.binary;
    let numstat = if let Some(parent) = &parent {
        run_git(root, &["diff", "--numstat", parent, hash, "--", path])
    } else {
        run_git(
            root,
            &["diff-tree", "--root", "--no-commit-id", "-r", "--numstat", hash, "--", path],
        )
    }
    .unwrap_or_default();
    let stat = parse_numstat(&numstat).first().copied();
    Ok(GitDiff {
        path: path.to_string(),
        orig_path: orig_path.map(|value| value.to_string()),
        old_content: old_file.content,
        new_content: new_file.content,
        language: language_for_path(path),
        binary,
        truncated: old_file.truncated || new_file.truncated,
        additions: stat.map(|value| value.0).unwrap_or(0),
        deletions: stat.map(|value| value.1).unwrap_or(0),
        status: status.unwrap_or("M").to_string(),
        old_label: parent
            .as_ref()
            .map(|value| value[..7.min(value.len())].to_string())
            .unwrap_or_else(|| "empty".into()),
        new_label: hash[..7.min(hash.len())].to_string(),
        mode: "commit".into(),
        revision: Some(hash.to_string()),
    })
}

pub fn get_branches(root: &Path) -> Result<Vec<GitBranch>, String> {
    let output = run_git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)%1f%(refname:short)%1f%(objectname:short)%1f%(upstream:short)%1f%(HEAD)%1f%(committerdate:iso-strict)%1f%(subject)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut branches = Vec::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\x1f').collect();
        if fields.len() < 7 || fields[0].ends_with("/HEAD") {
            continue;
        }
        branches.push(GitBranch {
            name: fields[1].to_string(),
            full_name: fields[0].to_string(),
            remote: fields[0].starts_with("refs/remotes/"),
            current: fields[4].trim() == "*",
            upstream: if fields[3].is_empty() { None } else { Some(fields[3].to_string()) },
            date: fields[5].to_string(),
            subject: fields[6].to_string(),
            hash: fields[2].to_string(),
        });
    }
    branches.sort_by(|a, b| {
        b.current
            .cmp(&a.current)
            .then_with(|| a.remote.cmp(&b.remote))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(branches)
}

pub fn get_tags(root: &Path) -> Result<Vec<GitTag>, String> {
    let output = run_git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:short)%1f%(objectname:short)%1f%(creatordate:iso-strict)%1f%(subject)",
            "refs/tags",
        ],
    )?;
    let mut tags = Vec::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\x1f').collect();
        if fields.len() < 4 {
            continue;
        }
        tags.push(GitTag {
            name: fields[0].to_string(),
            hash: fields[1].to_string(),
            date: fields[2].to_string(),
            subject: fields[3].to_string(),
        });
    }
    tags.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.name.cmp(&b.name)));
    Ok(tags)
}

pub fn get_blame(root: &Path, path: &str) -> Result<Vec<GitBlameLine>, String> {
    let output = run_git(root, &["blame", "--line-porcelain", "-w", "--", path])?;
    let mut result = parse_blame(&output);
    result.sort_by_key(|line| line.line);
    Ok(result)
}

fn parse_blame(output: &str) -> Vec<GitBlameLine> {
    let lines: Vec<&str> = output.lines().collect();
    let mut result = Vec::new();
    let header = regex::Regex::new(r"^([0-9a-f]{40}) \d+ (\d+)(?: \d+)?$").unwrap();
    let mut i = 0usize;
    while i < lines.len() {
        let Some(caps) = header.captures(lines[i]) else {
            i += 1;
            continue;
        };
        let hash = caps[1].to_string();
        let line_number: u32 = caps[2].parse().unwrap_or(1);
        i += 1;
        let mut meta = std::collections::HashMap::new();
        while i < lines.len() && !lines[i].starts_with('\t') {
            if let Some((key, value)) = lines[i].split_once(' ') {
                meta.insert(key.to_string(), value.to_string());
            }
            i += 1;
        }
        if i < lines.len() && lines[i].starts_with('\t') {
            i += 1;
        }
        let uncommitted = hash.chars().all(|ch| ch == '0');
        let time: i64 = meta
            .get("author-time")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let date = chrono::DateTime::<chrono::Utc>::from_timestamp(time, 0)
            .map(|value| value.to_rfc3339())
            .unwrap_or_default();
        result.push(GitBlameLine {
            line: line_number,
            hash: if uncommitted { String::new() } else { hash.clone() },
            short_hash: if uncommitted {
                "working".into()
            } else {
                hash[..7.min(hash.len())].to_string()
            },
            author: if uncommitted {
                "You".into()
            } else {
                meta.get("author").cloned().unwrap_or_else(|| "Unknown".into())
            },
            author_email: meta
                .get("author-mail")
                .map(|value| value.trim_matches(|ch| ch == '<' || ch == '>').to_string())
                .unwrap_or_default(),
            date,
            summary: if uncommitted {
                "Uncommitted changes".into()
            } else {
                meta.get("summary").cloned().unwrap_or_default()
            },
        });
    }
    result
}

pub fn get_file_at_rev(root: &Path, revision: &str, path: &str) -> Result<FileContent, String> {
    let file = show_file(root, revision, path)?;
    Ok(FileContent {
        path: path.to_string(),
        content: file.content,
        size: file.size,
        mtime_ms: 0.0,
        language: language_for_path(path),
        is_binary: file.binary,
        truncated: file.truncated,
        revision: Some(revision.to_string()),
        revision_label: Some(revision[..7.min(revision.len())].to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    #[test]
    fn parses_porcelain_v2_with_nul_terminated_headers() {
        let output = "# branch.oid 81f58b642bfa03cb543845b007d1351daaef62d6\0# branch.head main_to_temp\0# branch.upstream origin/main_to_temp\0# branch.ab +1 -2\0\
1 .M N... 100644 100644 100644 10bcdfe03b7416829d666214a68d848a08b87491 10bcdfe03b7416829d666214a68d848a08b87491 cst/src/Foo.java\0\
? notes/new.txt\0\
2 R. N... 100644 100644 100644 10bcdfe03b7416829d666214a68d848a08b87491 10bcdfe03b7416829d666214a68d848a08b87491 R100 new.txt\0old.txt\0";
        let status = parse_status(output, Path::new("/tmp/repo"));
        assert_eq!(status.branch.as_deref(), Some("main_to_temp"));
        assert_eq!(status.ahead, 1);
        assert_eq!(status.behind, 2);
        assert_eq!(status.unstaged.len(), 1);
        assert_eq!(status.unstaged[0].path, "cst/src/Foo.java");
        assert_eq!(status.untracked[0].path, "notes/new.txt");
        assert_eq!(status.staged[0].path, "new.txt");
        assert_eq!(status.staged[0].orig_path.as_deref(), Some("old.txt"));
        assert!(!status.clean);
    }

    #[test]
    fn parses_log_records_and_refs() {
        let output = "abc\0abc1234\0def\0Ada\0ada@example.com\02026-11-17T10:00:00+08:00\0fix: parser\0HEAD -> main, origin/main, tag: v1\0\x1e\n";
        let commits = parse_log(output);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "abc");
        assert_eq!(commits[0].parents, vec!["def"]);
        assert_eq!(commits[0].subject, "fix: parser");
        assert!(commits[0].refs.iter().any(|item| item.name == "main" && item.current == Some(true)));
        assert!(commits[0].refs.iter().any(|item| item.name == "v1" && item.r#type == "tag"));
    }

    #[test]
    fn parses_name_status_and_numstat() {
        let entries = parse_name_status("M\0src/A.java\0R100\0old/B.java\0new/B.java\0");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].1, "src/A.java");
        assert_eq!(entries[1].2.as_deref(), Some("old/B.java"));
        let stats = parse_numstat("7\t3\tsrc/A.java\n-\t-\tassets/logo.png\n");
        assert_eq!(stats[0], (7, 3, false));
        assert!(stats[1].2);
    }

    #[test]
    fn parses_blame_porcelain() {
        let hash = "1234567890123456789012345678901234567890";
        let output = format!(
            "{hash} 10 10 1\nauthor Ada\nauthor-mail <ada@example.com>\nauthor-time 1763350000\nauthor-tz +0800\ncommitter Ada\ncommitter-mail <ada@example.com>\ncommitter-time 1763350000\ncommitter-tz +0800\nsummary fix parser\nfilename src/A.java\n\tint value = 1;\n"
        );
        let lines = parse_blame(&output);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line, 10);
        assert_eq!(lines[0].author, "Ada");
        assert_eq!(lines[0].summary, "fix parser");
    }

    #[test]
    fn capped_output_returns_short_text() {
        let child = Command::new("/bin/echo")
            .arg("hello")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let buffer = capped_output(child, 100, Duration::from_secs(2)).unwrap();
        assert_eq!(buffer, b"hello\n");
    }

    #[test]
    fn capped_output_stops_a_huge_stream() {
        let child = Command::new("/usr/bin/yes")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let buffer = capped_output(child, 1024, Duration::from_secs(2)).unwrap();
        assert!(buffer.len() > 1024);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn capped_output_times_out() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let error = capped_output(child, 100, Duration::from_millis(300)).unwrap_err();
        assert!(error.contains("没有返回"));
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
