use crate::files::HIDDEN_DIRS;
use crate::index::{invalidate, IndexState};
use crate::types::WorkspaceChangeEvent;
use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// 安静这么久才把攒下的变化发给前端。
const QUIET: Duration = Duration::from_millis(280);
/// 构建、批量检出这类场景事件会连绵不断，安静期永远等不到；攒到这么久就强制发一次。
const MAX_WAIT: Duration = Duration::from_millis(1500);

pub struct WatcherHandle {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WatcherHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

/// `base` 本身，或者在它下面。按字符串比较，所以两边必须已经统一成 / 分隔。
fn is_under(base: &str, absolute: &str) -> bool {
    absolute == base
        || absolute
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// .git 里哪些变化会影响提交历史、分支、暂存区。objects 在 fetch/commit/gc 时写个不停，
/// *.lock 只是中间状态（真正生效的是随后的重命名），都不值得让前端重新读一遍历史。
fn git_meta_relevant(inside_git: &[&str]) -> bool {
    if matches!(
        inside_git.first().copied(),
        Some("objects" | "lfs" | "hooks" | "info" | "logs" | "rr-cache")
    ) {
        return false;
    }
    let name = inside_git.last().copied().unwrap_or("");
    !(name.ends_with(".lock") || name == "FETCH_HEAD" || name == "COMMIT_EDITMSG")
}

struct Repo {
    /// 原样返回给前端的仓库根；前端按字符串精确匹配它。
    original: String,
    base: String,
    /// 仓库在工作区之外（工作区只是仓库的子目录）时，要单独盯着它的 .git。
    outside_git: Option<PathBuf>,
}

/// 工作区的各种写法：用户给的路径，以及解开符号链接后的真实路径。
/// macOS 的 FSEvents 只报真实路径，Linux 的 inotify 按监听时的写法报，两种都要认。
fn workspace_roots(root: &Path) -> Vec<PathBuf> {
    let mut roots = vec![root.to_path_buf()];
    // Windows 上 canonicalize 会带 \\?\ 前缀，和事件里的路径对不上，反而有害。
    #[cfg(not(windows))]
    if let Ok(real) = std::fs::canonicalize(root) {
        if real != root {
            roots.push(real);
        }
    }
    roots
}

pub fn start_watcher(
    app: AppHandle,
    index: Arc<Mutex<IndexState>>,
    root: PathBuf,
    repo_roots: Vec<String>,
) -> Result<WatcherHandle, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    // 监听建立不起来时必须让调用方知道，否则界面一切正常、文件变化却永远不刷新。
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let thread = std::thread::spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = match notify::recommended_watcher(move |result| {
            let _ = tx.send(result);
        }) {
            Ok(watcher) => watcher,
            Err(error) => {
                let _ = ready_tx.send(Err(format!("无法启动文件监听：{error}")));
                return;
            }
        };
        if let Err(error) = watcher.watch(&root, RecursiveMode::Recursive) {
            let _ = ready_tx.send(Err(format!("无法监听工作区：{error}")));
            return;
        }

        let roots = workspace_roots(&root);
        let root_bases: Vec<String> = roots.iter().map(|item| slashed(item)).collect();
        let repos: Vec<Repo> = repo_roots
            .iter()
            .map(|original| {
                let base = slashed(Path::new(original));
                let inside = root_bases.iter().any(|root_base| is_under(root_base, &base));
                let git_dir = Path::new(original).join(".git");
                let outside_git = (!inside && git_dir.is_dir()).then_some(git_dir);
                Repo {
                    original: original.clone(),
                    base,
                    outside_git,
                }
            })
            .collect();
        for repo in &repos {
            if let Some(git_dir) = &repo.outside_git {
                // HEAD、index、refs 的变化都发生在 .git 顶层或其下，提交、切分支靠它感知。
                if let Err(error) = watcher.watch(git_dir, RecursiveMode::Recursive) {
                    let _ = ready_tx.send(Err(format!("无法监听 Git 元数据：{error}")));
                    return;
                }
            }
        }
        let _ = ready_tx.send(Ok(()));

        let mut paths: HashSet<String> = HashSet::new();
        // git_roots：仓库里有任何变化（刷新 status）；meta_roots：.git 元数据变了（还要刷新历史）。
        let mut git_roots: HashSet<String> = HashSet::new();
        let mut meta_roots: HashSet<String> = HashSet::new();
        let mut tree_changed = false;
        let mut pending_since: Option<Instant> = None;

        loop {
            if stop_thread.load(Ordering::Relaxed) {
                break;
            }
            let received = rx.recv_timeout(QUIET);
            match &received {
                Ok(Ok(event)) => {
                    // 纯内容/元数据修改不影响目录树结构，不必触发文件树刷新。
                    let content_only = matches!(
                        event.kind,
                        EventKind::Modify(ModifyKind::Data(_))
                            | EventKind::Modify(ModifyKind::Metadata(_))
                    );
                    for path in &event.paths {
                        let relative = roots.iter().find_map(|base| path.strip_prefix(base).ok());
                        let Some(relative) = relative else {
                            for repo in &repos {
                                let Some(inside) = repo
                                    .outside_git
                                    .as_ref()
                                    .and_then(|git_dir| path.strip_prefix(git_dir).ok())
                                else {
                                    continue;
                                };
                                let inside = inside.to_string_lossy().replace('\\', "/");
                                let inside: Vec<&str> =
                                    inside.split('/').filter(|part| !part.is_empty()).collect();
                                if git_meta_relevant(&inside) {
                                    git_roots.insert(repo.original.clone());
                                    meta_roots.insert(repo.original.clone());
                                }
                            }
                            continue;
                        };
                        let rel = relative.to_string_lossy().replace('\\', "/");
                        let parts: Vec<&str> = rel.split('/').collect();
                        if parts
                            .iter()
                            .any(|part| *part != ".git" && HIDDEN_DIRS.contains(part))
                        {
                            continue;
                        }
                        let candidates: Vec<String> = root_bases
                            .iter()
                            .map(|base| {
                                if rel.is_empty() {
                                    base.clone()
                                } else {
                                    format!("{base}/{rel}")
                                }
                            })
                            .collect();
                        let git_position = parts.iter().position(|part| *part == ".git");
                        if let Some(position) = git_position {
                            if !git_meta_relevant(&parts[position + 1..]) {
                                continue;
                            }
                        } else {
                            if !content_only {
                                tree_changed = true;
                            }
                            paths.insert(rel);
                        }
                        for repo in &repos {
                            if candidates.iter().any(|absolute| is_under(&repo.base, absolute)) {
                                git_roots.insert(repo.original.clone());
                                if git_position.is_some() {
                                    meta_roots.insert(repo.original.clone());
                                }
                            }
                        }
                    }
                    if pending_since.is_none()
                        && (!paths.is_empty() || tree_changed || !git_roots.is_empty())
                    {
                        pending_since = Some(Instant::now());
                    }
                }
                Ok(Err(_)) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }

            let quiet = matches!(received, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
            let overdue = pending_since.is_some_and(|since| since.elapsed() >= MAX_WAIT);
            let has_pending = !paths.is_empty() || tree_changed || !git_roots.is_empty();
            if !(has_pending && (quiet || overdue)) {
                continue;
            }
            let event = WorkspaceChangeEvent {
                paths: paths.iter().cloned().collect(),
                git_roots: git_roots.iter().cloned().collect(),
                tree_changed,
            };
            let _ = app.emit("workspace:changed", event);
            if !meta_roots.is_empty() {
                let _ = app.emit(
                    "git:changed",
                    serde_json::json!({ "roots": meta_roots.iter().cloned().collect::<Vec<_>>() }),
                );
            }
            let invalid_paths: Vec<String> = paths.iter().cloned().collect();
            if !invalid_paths.is_empty() {
                invalidate(&app, &index, &invalid_paths);
            }
            paths.clear();
            git_roots.clear();
            meta_roots.clear();
            tree_changed = false;
            pending_since = None;
        }
        let _ = watcher.unwatch(Path::new(&root));
    });
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(WatcherHandle {
            stop,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            Err("文件监听线程启动失败".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_under_matches_whole_path_segments_only() {
        assert!(is_under("/work/app", "/work/app"));
        assert!(is_under("/work/app", "/work/app/src/a.rs"));
        assert!(!is_under("/work/app", "/work/app2/src/a.rs"));
        assert!(!is_under("/work/app", "/work"));
    }

    #[test]
    fn only_history_relevant_git_files_count_as_metadata() {
        assert!(git_meta_relevant(&["HEAD"]));
        assert!(git_meta_relevant(&["index"]));
        assert!(git_meta_relevant(&["refs", "heads", "main"]));
        assert!(git_meta_relevant(&["packed-refs"]));
        assert!(git_meta_relevant(&[]));
        assert!(!git_meta_relevant(&["objects", "ab", "cdef"]));
        assert!(!git_meta_relevant(&["index.lock"]));
        assert!(!git_meta_relevant(&["refs", "heads", "main.lock"]));
        assert!(!git_meta_relevant(&["logs", "HEAD"]));
        assert!(!git_meta_relevant(&["FETCH_HEAD"]));
    }

    #[test]
    fn windows_separators_are_normalized_before_comparing() {
        let base = slashed(Path::new("C:/code/repo"));
        let event = "C:\\code\\repo\\src\\main.rs".replace('\\', "/");
        assert!(is_under(&base, &event));
    }
}
