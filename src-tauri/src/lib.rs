mod commands;
mod db;
mod files;
mod git;
mod process;
mod index;
mod lang;
mod menu;
mod search;
mod state;
mod types;
mod watcher;

use state::AppState;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            app.manage(AppState::new(data_dir));
            menu::install(app)?;
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.center();
                let _ = window.show();
                let _ = window.set_focus();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::open_workspace,
            commands::choose_workspace,
            commands::open_dropped,
            commands::refresh_repos,
            commands::list_dir,
            commands::read_file,
            commands::reveal,
            commands::list_files,
            commands::search_files,
            commands::cancel_search,
            commands::definition,
            commands::hover,
            commands::document_symbols,
            commands::workspace_symbols,
            commands::references,
            commands::type_hierarchy,
            commands::call_hierarchy,
            commands::git_status,
            commands::git_log,
            commands::git_commit,
            commands::git_working_diff,
            commands::git_commit_diff,
            commands::git_branches,
            commands::git_tags,
            commands::git_blame,
            commands::git_file_at_rev,
            db::db_list_connections,
            db::db_save_connection,
            db::db_delete_connection,
            db::db_test_connection,
            db::db_connect,
            db::db_disconnect,
            db::db_cancel,
            db::db_list_tables,
            db::db_columns,
            db::db_query,
            db::db_table_rows,
            db::db_foreign_keys,
            db::db_follow,
        ])
        .run(tauri::generate_context!())
        .expect("error while running OnlyLook");
}
