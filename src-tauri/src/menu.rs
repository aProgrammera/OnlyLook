use crate::types::AppCommand;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager};

fn command_item(
    app: &AppHandle,
    id: &str,
    text: &str,
) -> tauri::Result<MenuItem<tauri::Wry>> {
    MenuItem::with_id(app, id, text, true, None::<&str>)
}

fn separator(app: &AppHandle) -> tauri::Result<PredefinedMenuItem<tauri::Wry>> {
    PredefinedMenuItem::separator(app)
}

pub fn install(app: &mut tauri::App) -> tauri::Result<()> {
    let handle = app.handle().clone();

    let about = PredefinedMenuItem::about(&handle, Some("关于 OnlyLook"), None)?;
    let sep_quit = separator(&handle)?;
    let quit = PredefinedMenuItem::quit(&handle, Some("退出 OnlyLook"))?;
    // 隐藏、隐藏其他、显示全部是 macOS 应用菜单。Windows 上「隐藏」会把窗口藏起来，没有托盘可以再打开。
    #[cfg(target_os = "macos")]
    let app_menu = {
        let sep_app = separator(&handle)?;
        let hide = PredefinedMenuItem::hide(&handle, Some("隐藏 OnlyLook"))?;
        let hide_others = PredefinedMenuItem::hide_others(&handle, Some("隐藏其他"))?;
        let show_all = PredefinedMenuItem::show_all(&handle, Some("显示全部"))?;
        Submenu::with_items(
            &handle,
            "OnlyLook",
            true,
            &[&about, &sep_app, &hide, &hide_others, &show_all, &sep_quit, &quit],
        )?
    };
    #[cfg(not(target_os = "macos"))]
    let app_menu = Submenu::with_items(&handle, "OnlyLook", true, &[&about, &sep_quit, &quit])?;

    let open_folder = command_item(&handle, "open-folder", "打开文件夹…")?;
    let close_tab = command_item(&handle, "close-tab", "关闭标签页")?;
    let close_window = command_item(&handle, "close-window", "关闭窗口")?;
    let sep_file = separator(&handle)?;
    let file_menu = Submenu::with_items(
        &handle,
        "文件",
        true,
        &[&open_folder, &sep_file, &close_tab, &close_window],
    )?;

    let undo = PredefinedMenuItem::undo(&handle, Some("撤销"))?;
    let redo = PredefinedMenuItem::redo(&handle, Some("重做"))?;
    let sep_edit1 = separator(&handle)?;
    let cut = PredefinedMenuItem::cut(&handle, Some("剪切"))?;
    let copy = PredefinedMenuItem::copy(&handle, Some("复制"))?;
    let paste = PredefinedMenuItem::paste(&handle, Some("粘贴"))?;
    let select_all = PredefinedMenuItem::select_all(&handle, Some("全选"))?;
    let sep_edit2 = separator(&handle)?;
    let find = command_item(&handle, "find", "在文件中查找…")?;
    let find_in_files = command_item(&handle, "find-in-files", "在文件夹中查找…")?;
    let edit_menu = Submenu::with_items(
        &handle,
        "编辑",
        true,
        &[
            &undo,
            &redo,
            &sep_edit1,
            &cut,
            &copy,
            &paste,
            &select_all,
            &sep_edit2,
            &find,
            &find_in_files,
        ],
    )?;

    let toggle_sidebar = command_item(&handle, "toggle-sidebar", "显示/隐藏侧栏")?;
    let show_code = command_item(&handle, "show-code", "打开代码视图")?;
    let show_db = command_item(&handle, "show-db", "数据库")?;
    let toggle_theme = command_item(&handle, "toggle-theme", "切换日间/夜间主题")?;
    let toggle_wrap = command_item(&handle, "toggle-word-wrap", "自动换行")?;
    let toggle_minimap = command_item(&handle, "toggle-minimap", "代码缩略图")?;
    let toggle_blame = command_item(&handle, "toggle-blame", "Git Blame")?;
    let sep_view1 = separator(&handle)?;
    let zoom_in = command_item(&handle, "increase-font", "增大字号")?;
    let zoom_out = command_item(&handle, "decrease-font", "减小字号")?;
    let zoom_reset = command_item(&handle, "reset-font", "重置字号")?;
    let sep_view2 = separator(&handle)?;
    let fullscreen = PredefinedMenuItem::fullscreen(&handle, Some("全屏"))?;
    let view_menu = Submenu::with_items(
        &handle,
        "视图",
        true,
        &[
            &toggle_sidebar,
            &show_code,
            &show_db,
            &toggle_theme,
            &toggle_wrap,
            &toggle_minimap,
            &toggle_blame,
            &sep_view1,
            &zoom_in,
            &zoom_out,
            &zoom_reset,
            &sep_view2,
            &fullscreen,
        ],
    )?;

    let back = command_item(&handle, "back", "后退")?;
    let forward = command_item(&handle, "forward", "前进")?;
    let sep_go1 = separator(&handle)?;
    let quick_open = command_item(&handle, "quick-open", "快速打开…")?;
    let palette = command_item(&handle, "command-palette", "命令面板…")?;
    let sep_go2 = separator(&handle)?;
    let document_symbols = command_item(&handle, "document-symbols", "转到文件内符号…")?;
    let workspace_symbols = command_item(&handle, "workspace-symbols", "转到工作区符号…")?;
    let go_to_line = command_item(&handle, "go-to-line", "转到行…")?;
    let goto_definition = command_item(&handle, "goto-definition", "转到定义")?;
    let find_references = command_item(&handle, "find-references", "查找引用")?;
    let type_hierarchy = command_item(&handle, "type-hierarchy", "类型上下级")?;
    let call_hierarchy = command_item(&handle, "call-hierarchy", "调用上下级")?;
    let recent_files = command_item(&handle, "recent-files", "最近文件…")?;
    let go_menu = Submenu::with_items(
        &handle,
        "前往",
        true,
        &[
            &back,
            &forward,
            &sep_go1,
            &quick_open,
            &recent_files,
            &palette,
            &sep_go2,
            &goto_definition,
            &find_references,
            &type_hierarchy,
            &call_hierarchy,
            &document_symbols,
            &workspace_symbols,
            &go_to_line,
        ],
    )?;

    let show_git = command_item(&handle, "show-git", "打开 Git 视图")?;
    let show_changes = command_item(&handle, "show-changes", "查看工作区变更")?;
    let file_history = command_item(&handle, "file-history", "文件历史")?;
    let selection_history = command_item(&handle, "selection-history", "选区历史")?;
    let git_blame = command_item(&handle, "toggle-blame", "显示 Git Blame")?;
    let sep_git = separator(&handle)?;
    let refresh_git = command_item(&handle, "refresh-git", "刷新 Git 状态")?;
    let git_menu = Submenu::with_items(
        &handle,
        "Git",
        true,
        &[
            &show_git,
            &show_changes,
            &file_history,
            &selection_history,
            &git_blame,
            &sep_git,
            &refresh_git,
        ],
    )?;

    let minimize = PredefinedMenuItem::minimize(&handle, Some("最小化"))?;
    let maximize = PredefinedMenuItem::maximize(&handle, Some("缩放"))?;
    #[cfg(target_os = "macos")]
    let window_menu = {
        let sep_window = separator(&handle)?;
        let front = PredefinedMenuItem::bring_all_to_front(&handle, Some("前置全部窗口"))?;
        Submenu::with_items(
            &handle,
            "窗口",
            true,
            &[&minimize, &maximize, &sep_window, &front],
        )?
    };
    #[cfg(not(target_os = "macos"))]
    let window_menu = Submenu::with_items(&handle, "窗口", true, &[&minimize, &maximize])?;

    let shortcuts = command_item(&handle, "show-shortcuts", "键盘快捷键")?;
    let help_menu = Submenu::with_items(&handle, "帮助", true, &[&shortcuts])?;

    let menu = Menu::with_items(
        &handle,
        &[
            &app_menu,
            &file_menu,
            &edit_menu,
            &view_menu,
            &go_menu,
            &git_menu,
            &window_menu,
            &help_menu,
        ],
    )?;
    app.set_menu(menu)?;

    app.on_menu_event(|app, event| {
        let id: &str = event.id().as_ref();
        if id == "close-window" {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.close();
            }
            return;
        }
        let command = match id {
            "open-folder" => "open-folder",
            "close-tab" => "close-tab",
            "toggle-sidebar" => "toggle-sidebar",
            "show-code" => "show-code",
            "show-db" => "show-db",
            "toggle-theme" => "toggle-theme",
            "toggle-word-wrap" => "toggle-word-wrap",
            "toggle-minimap" => "toggle-minimap",
            "toggle-blame" => "toggle-blame",
            "increase-font" => "increase-font",
            "decrease-font" => "decrease-font",
            "reset-font" => "reset-font",
            "back" => "back",
            "forward" => "forward",
            "quick-open" => "quick-open",
            "command-palette" => "command-palette",
            "document-symbols" => "document-symbols",
            "workspace-symbols" => "workspace-symbols",
            "go-to-line" => "go-to-line",
            "goto-definition" => "goto-definition",
            "find-references" => "find-references",
            "type-hierarchy" => "type-hierarchy",
            "call-hierarchy" => "call-hierarchy",
            "selection-history" => "selection-history",
            "recent-files" => "recent-files",
            "find" => "find",
            "find-in-files" => "find-in-files",
            "show-git" => "show-git",
            "show-changes" => "show-changes",
            "file-history" => "file-history",
            "refresh-git" => "refresh-git",
            "show-shortcuts" => "show-shortcuts",
            _ => return,
        };
        let _ = app.emit(
            "app:command",
            AppCommand {
                command: command.to_string(),
                payload: None,
            },
        );
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_focus();
        }
    });

    Ok(())
}
