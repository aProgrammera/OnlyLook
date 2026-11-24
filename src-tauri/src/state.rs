use crate::db::DbState;
use crate::files::is_dir;
use crate::git::get_repo_snapshot;
use crate::index::{start_indexing, IndexState};
use crate::types::{AppStateData, RecentWorkspace, WorkspaceInfo};
use crate::watcher::{start_watcher, WatcherHandle};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

pub struct AppState {
    pub workspace: Mutex<Option<WorkspaceInfo>>,
    pub data: Mutex<AppStateData>,
    pub index: Arc<Mutex<IndexState>>,
    pub searches: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    pub watcher: Mutex<Option<WatcherHandle>>,
    pub db: DbState,
    pub data_dir: PathBuf,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Self {
        let mut data = AppStateData::default();
        if let Ok(raw) = fs::read_to_string(data_dir.join("state.json")) {
            if let Ok(parsed) = serde_json::from_str::<AppStateData>(&raw) {
                data = parsed;
                data.recent.truncate(12);
            }
        }
        Self {
            workspace: Mutex::new(None),
            data: Mutex::new(data),
            index: Arc::new(Mutex::new(IndexState::default())),
            searches: Mutex::new(HashMap::new()),
            watcher: Mutex::new(None),
            db: DbState::new(),
            data_dir,
        }
    }

    pub fn data_snapshot(&self) -> AppStateData {
        self.data.lock().unwrap().clone()
    }

    pub fn current_workspace(&self) -> Option<WorkspaceInfo> {
        self.workspace.lock().unwrap().clone()
    }

    pub fn save(&self) {
        let data = self.data.lock().unwrap().clone();
        let _ = fs::create_dir_all(&self.data_dir);
        if let Ok(raw) = serde_json::to_string_pretty(&data) {
            let path = self.data_dir.join("state.json");
            let tmp = self.data_dir.join("state.json.tmp");
            if fs::write(&tmp, raw).is_ok() {
                let _ = fs::rename(tmp, path);
            }
        }
    }

    pub fn stop_watcher(&self) {
        if let Some(mut watcher) = self.watcher.lock().unwrap().take() {
            watcher.stop();
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub fn open_workspace(app: &AppHandle, state: &AppState, path: &Path) -> Result<WorkspaceInfo, String> {
    if !is_dir(path) {
        return Err("文件夹不存在".into());
    }
    let (repos, statuses) = get_repo_snapshot(path);
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("workspace")
        .to_string();
    let info = WorkspaceInfo {
        path: path.to_string_lossy().to_string(),
        name: name.clone(),
        repos: repos.clone(),
        statuses,
    };
    *state.workspace.lock().unwrap() = Some(info.clone());
    {
        let mut data = state.data.lock().unwrap();
        data.last_workspace = Some(info.path.clone());
        data.recent.retain(|item| item.path != info.path);
        data.recent.insert(
            0,
            RecentWorkspace {
                path: info.path.clone(),
                name,
                opened_at: now_ms(),
            },
        );
        data.recent.truncate(12);
    }
    state.save();

    state.stop_watcher();
    let repo_roots = repos.iter().map(|repo| repo.root.clone()).collect::<Vec<_>>();
    match start_watcher(
        app.clone(),
        state.index.clone(),
        path.to_path_buf(),
        repo_roots,
    ) {
        Ok(watcher) => {
            *state.watcher.lock().unwrap() = Some(watcher);
        }
        Err(_) => {}
    }
    start_indexing(app.clone(), state.index.clone(), path.to_path_buf());
    Ok(info)
}

pub fn refresh_repos(app: &AppHandle, state: &AppState) -> Result<Option<WorkspaceInfo>, String> {
    let Some(current) = state.current_workspace() else {
        return Ok(None);
    };
    let path = PathBuf::from(&current.path);
    let (repos, statuses) = get_repo_snapshot(&path);
    let info = WorkspaceInfo {
        path: current.path.clone(),
        name: current.name.clone(),
        repos: repos.clone(),
        statuses,
    };
    *state.workspace.lock().unwrap() = Some(info.clone());

    state.stop_watcher();
    let repo_roots = repos.iter().map(|repo| repo.root.clone()).collect::<Vec<_>>();
    if let Ok(watcher) = start_watcher(
        app.clone(),
        state.index.clone(),
        path,
        repo_roots,
    ) {
        *state.watcher.lock().unwrap() = Some(watcher);
    }
    Ok(Some(info))
}

pub fn initial_path() -> Option<String> {
    let current_exe = std::env::current_exe().ok();
    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            continue;
        }
        let path = Path::new(&arg);
        if !path.is_absolute() || !path.exists() {
            continue;
        }
        if let Some(current_exe) = &current_exe {
            if path == current_exe {
                continue;
            }
        }
        return Some(arg);
    }
    None
}

pub fn is_repo_allowed(state: &AppState, root: &str) -> bool {
    state
        .current_workspace()
        .map(|workspace| workspace.repos.iter().any(|repo| repo.root == root))
        .unwrap_or(false)
}
