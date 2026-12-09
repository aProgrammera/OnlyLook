use crate::files::{
    list_dir as list_dir_internal, read_raw_file, read_workspace_file, safe_join, text_from_buffer,
};
use crate::git;
use crate::index;
use crate::search;
use crate::state::{
    initial_path, is_repo_allowed, open_workspace as open_workspace_internal,
    refresh_repos as refresh_repos_internal, AppState,
};
use crate::types::{
    BootstrapResult, CallHierarchy, DefinitionRequest, DirEntry, FileContent, FileList, GitBlameLine,
    GitBranch, GitCommitDetail, GitDiff, GitLogOptions, GitLogResult, GitStatus, GitTag,
    HoverResult, OpenDroppedResult, ReferenceResult, SearchOptions, SearchResult, SymbolInfo,
    SymbolLocation, TypeHierarchy, WorkspaceInfo,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

fn current_root(state: &AppState) -> Result<PathBuf, String> {
    state
        .current_workspace()
        .map(|workspace| PathBuf::from(workspace.path))
        .ok_or_else(|| "尚未打开文件夹".to_string())
}

fn repo_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || Path::new(path).is_absolute()
        || path.split('/').any(|part| part == "..")
    {
        return Err("非法的仓库路径".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn bootstrap(app: AppHandle, state: State<'_, AppState>) -> Result<BootstrapResult, String> {
    Ok(BootstrapResult {
        state: state.data_snapshot(),
        current: state.current_workspace(),
        version: app.package_info().version.to_string(),
        initial_path: initial_path(),
    })
}

/// 打开工作区要跑 git status、等旧 watcher 线程退出，都是阻塞调用，不能占着异步运行时的工作线程。
async fn open_blocking(app: AppHandle, path: PathBuf) -> Result<WorkspaceInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        open_workspace_internal(&app, &state, &path)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn open_workspace(app: AppHandle, path: String) -> Result<WorkspaceInfo, String> {
    open_blocking(app, PathBuf::from(path)).await
}

#[tauri::command]
pub async fn choose_workspace(app: AppHandle) -> Result<Option<WorkspaceInfo>, String> {
    let folder = tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("打开文件夹")
            .pick_folder()
    })
    .await
    .map_err(|error| error.to_string())?;
    match folder {
        Some(path) => open_blocking(app, path).await.map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn open_dropped(app: AppHandle, path: String) -> Result<OpenDroppedResult, String> {
    let dropped = PathBuf::from(&path);
    if dropped.is_dir() {
        let workspace = open_blocking(app, dropped).await?;
        Ok(OpenDroppedResult {
            workspace,
            file: None,
        })
    } else if dropped.is_file() {
        let parent = dropped
            .parent()
            .ok_or_else(|| "无法定位文件所在文件夹".to_string())?
            .to_path_buf();
        let workspace = open_blocking(app, parent).await?;
        Ok(OpenDroppedResult {
            workspace,
            file: Some(path),
        })
    } else {
        Err("路径不存在".into())
    }
}

#[tauri::command]
pub async fn refresh_repos(app: AppHandle) -> Result<Option<WorkspaceInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        refresh_repos_internal(&app, &state)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_dir(state: State<'_, AppState>, path: String) -> Result<Vec<DirEntry>, String> {
    let root = current_root(&state)?;
    tauri::async_runtime::spawn_blocking(move || list_dir_internal(&root, &path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn read_file(state: State<'_, AppState>, path: String) -> Result<FileContent, String> {
    let root = current_root(&state)?;
    tauri::async_runtime::spawn_blocking(move || read_workspace_file(&root, &path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn reveal(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let root = current_root(&state)?;
    let absolute = safe_join(&root, &path)?;
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("explorer");
        command.arg(format!("/select,{}", absolute.display()));
        command
    } else {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(absolute);
        command
    };
    command.spawn().map_err(|error| error.to_string())?;
    Ok(())
}

/// 索引线程遍历过同一个工作区时直接复用结果；watcher 事件会增量维护它。
fn cached_files(state: &AppState, root: &Path) -> Option<Arc<Vec<String>>> {
    let index = crate::state::lock(&state.index);
    if index.files_ready && index.root.as_deref() == Some(root) {
        Some(Arc::clone(&index.all_files))
    } else {
        None
    }
}

#[tauri::command]
pub async fn list_files(state: State<'_, AppState>) -> Result<FileList, String> {
    let root = current_root(&state)?;
    if let Some(files) = cached_files(&state, &root) {
        return Ok(FileList(files));
    }
    tauri::async_runtime::spawn_blocking(move || FileList(Arc::new(search::list_files(&root))))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn search_files(
    state: State<'_, AppState>,
    request_id: u64,
    options: SearchOptions,
) -> Result<SearchResult, String> {
    let root = current_root(&state)?;
    let cached = cached_files(&state, &root);
    let token = Arc::new(AtomicBool::new(false));
    {
        let mut searches = crate::state::lock(&state.searches);
        if let Some(previous) = searches.insert(request_id, token.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
    }
    let token_for_search = token.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        search::search_files(&root, &options, token_for_search, cached)
    })
    .await
    .map_err(|error| error.to_string())?;
    crate::state::lock(&state.searches).remove(&request_id);
    Ok(result)
}

#[tauri::command]
pub async fn cancel_search(state: State<'_, AppState>, request_id: u64) -> Result<(), String> {
    if let Some(token) = crate::state::lock(&state.searches).remove(&request_id) {
        token.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
pub async fn definition(
    state: State<'_, AppState>,
    request: DefinitionRequest,
) -> Result<Vec<SymbolLocation>, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = crate::state::lock(&index);
        index::definition(&state, &request)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn hover(
    state: State<'_, AppState>,
    request: DefinitionRequest,
) -> Result<Option<HoverResult>, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = crate::state::lock(&index);
        index::hover(&state, &request)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn document_symbols(
    state: State<'_, AppState>,
    file: String,
) -> Result<Vec<SymbolInfo>, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = crate::state::lock(&index);
        index::document_symbols(&state, &file)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn workspace_symbols(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SymbolInfo>, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = crate::state::lock(&index);
        index::workspace_symbols(&state, &query, limit.unwrap_or(100))
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn references(
    state: State<'_, AppState>,
    request: DefinitionRequest,
) -> Result<ReferenceResult, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let plan = {
            let guard = crate::state::lock(&index);
            index::plan_references(&guard, &request)
        };
        let Some(plan) = plan else {
            return ReferenceResult {
                word: request.word,
                matches: Vec::new(),
                truncated: false,
            };
        };
        let searched = search::search_files(
            &plan.root,
            &SearchOptions {
                query: plan.word.clone(),
                case_sensitive: true,
                whole_word: true,
                regex: false,
                include: String::new(),
                exclude: String::new(),
            },
            Arc::new(AtomicBool::new(false)),
            plan.files.clone(),
        );
        index::finish_references(&plan, searched)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn type_hierarchy(
    state: State<'_, AppState>,
    request: DefinitionRequest,
) -> Result<TypeHierarchy, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = crate::state::lock(&index);
        index::type_hierarchy(&guard, &request)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn call_hierarchy(
    state: State<'_, AppState>,
    request: DefinitionRequest,
) -> Result<CallHierarchy, String> {
    let index = state.index.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let prepared = {
            let guard = crate::state::lock(&index);
            index::call_focus(&guard, &request).map(|focus| (guard.root.clone(), focus))
        };
        let Some((root, focus)) = prepared else {
            return CallHierarchy {
                name: request.word,
                callers: Vec::new(),
                callees: Vec::new(),
            };
        };
        let body = root
            .as_ref()
            .map(|root| method_body(&focus.file, focus.line, focus.end_line, root))
            .unwrap_or_default();
        let guard = crate::state::lock(&index);
        index::answer_call(&guard, &request, &body)
    })
    .await
    .map_err(|error| error.to_string())
}

fn method_body(file: &str, start: u32, end: u32, root: &Path) -> String {
    let path = root.join(file);
    let Ok(meta) = std::fs::metadata(&path) else {
        return String::new();
    };
    if meta.len() > 1_000_000 {
        return String::new();
    }
    // GBK 等非 UTF-8 源文件读不进 read_to_string，调用上下级就会整段丢失。
    let Ok(raw) = read_raw_file(&path, 1_000_000) else {
        return String::new();
    };
    if raw.binary {
        return String::new();
    }
    let text = text_from_buffer(&raw.buffer);
    let start = start.max(1) as usize;
    let end = end.max(start as u32) as usize;
    text.lines()
        .skip(start - 1)
        .take((end - start + 1).min(400))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tauri::command]
pub async fn git_status(state: State<'_, AppState>, repo_root: String) -> Result<GitStatus, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || git::get_status(&root))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_log(
    state: State<'_, AppState>,
    options: GitLogOptions,
) -> Result<GitLogResult, String> {
    if !is_repo_allowed(&state, &options.repo_root) {
        return Err("未知的仓库".into());
    }
    tauri::async_runtime::spawn_blocking(move || git::get_log(&options))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_commit(
    state: State<'_, AppState>,
    repo_root: String,
    hash: String,
) -> Result<GitCommitDetail, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || git::get_commit(&root, &hash))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_working_diff(
    state: State<'_, AppState>,
    repo_root: String,
    path: String,
    staged: bool,
    orig_path: Option<String>,
    status: Option<String>,
) -> Result<GitDiff, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    repo_path(&path)?;
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || {
        git::get_working_diff(
            &root,
            &path,
            staged,
            orig_path.as_deref(),
            status.as_deref(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_commit_diff(
    state: State<'_, AppState>,
    repo_root: String,
    hash: String,
    path: String,
    orig_path: Option<String>,
    status: Option<String>,
) -> Result<GitDiff, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    repo_path(&path)?;
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || {
        git::get_commit_diff(
            &root,
            &hash,
            &path,
            orig_path.as_deref(),
            status.as_deref(),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_branches(
    state: State<'_, AppState>,
    repo_root: String,
) -> Result<Vec<GitBranch>, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || git::get_branches(&root))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_tags(state: State<'_, AppState>, repo_root: String) -> Result<Vec<GitTag>, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || git::get_tags(&root))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_blame(
    state: State<'_, AppState>,
    repo_root: String,
    path: String,
) -> Result<Vec<GitBlameLine>, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    repo_path(&path)?;
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || git::get_blame(&root, &path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn git_file_at_rev(
    state: State<'_, AppState>,
    repo_root: String,
    rev: String,
    path: String,
) -> Result<FileContent, String> {
    if !is_repo_allowed(&state, &repo_root) {
        return Err("未知的仓库".into());
    }
    repo_path(&path)?;
    let root = PathBuf::from(repo_root);
    tauri::async_runtime::spawn_blocking(move || git::get_file_at_rev(&root, &rev, &path))
        .await
        .map_err(|error| error.to_string())?
}
