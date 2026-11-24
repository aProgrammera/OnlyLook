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
use std::time::Duration;
use tauri::{AppHandle, Emitter};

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

pub fn start_watcher(
    app: AppHandle,
    index: Arc<Mutex<IndexState>>,
    root: PathBuf,
    repo_roots: Vec<String>,
) -> Result<WatcherHandle, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let thread = std::thread::spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = match notify::recommended_watcher(move |result| {
            let _ = tx.send(result);
        }) {
            Ok(watcher) => watcher,
            Err(_) => return,
        };
        if watcher.watch(&root, RecursiveMode::Recursive).is_err() {
            return;
        }
        let mut paths: HashSet<String> = HashSet::new();
        let mut git_roots: HashSet<String> = HashSet::new();
        let mut tree_changed = false;

        loop {
            if stop_thread.load(Ordering::Relaxed) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(280)) {
                Ok(Ok(event)) => {
                    // 纯内容/元数据修改不影响目录树结构，不必触发文件树刷新。
                    let content_only = matches!(
                        event.kind,
                        EventKind::Modify(ModifyKind::Data(_))
                            | EventKind::Modify(ModifyKind::Metadata(_))
                    );
                    for path in event.paths {
                        let Ok(relative) = path.strip_prefix(&root) else {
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
                        let absolute = path.to_string_lossy().to_string();
                        let in_git = parts.contains(&".git");
                        if in_git {
                            for repo_root in &repo_roots {
                                if absolute == *repo_root
                                    || absolute.starts_with(&format!("{repo_root}/"))
                                {
                                    git_roots.insert(repo_root.clone());
                                }
                            }
                        } else {
                            if !content_only {
                                tree_changed = true;
                            }
                            paths.insert(rel);
                            for repo_root in &repo_roots {
                                if absolute.starts_with(&format!("{repo_root}/")) {
                                    git_roots.insert(repo_root.clone());
                                }
                            }
                        }
                    }
                }
                Ok(Err(_)) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if !paths.is_empty() || tree_changed || !git_roots.is_empty() {
                        let event = WorkspaceChangeEvent {
                            paths: paths.iter().cloned().collect(),
                            git_roots: git_roots.iter().cloned().collect(),
                            tree_changed,
                        };
                        let _ = app.emit("workspace:changed", event);
                        if !git_roots.is_empty() {
                            let _ = app.emit(
                                "git:changed",
                                serde_json::json!({ "roots": git_roots.iter().cloned().collect::<Vec<_>>() }),
                            );
                        }
                        let invalid_paths: Vec<String> = paths.iter().cloned().collect();
                        if !invalid_paths.is_empty() {
                            invalidate(&app, &index, &invalid_paths);
                        }
                        paths.clear();
                        git_roots.clear();
                        tree_changed = false;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let _ = watcher.unwatch(Path::new(&root));
    });
    Ok(WatcherHandle {
        stop,
        thread: Some(thread),
    })
}
