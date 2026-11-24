use std::process::Command;

/// 主程序是图形界面。Windows 会给它拉起的每个控制台程序（git、python）单独开一个窗口。
pub fn quiet(command: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW
        command.creation_flags(0x0800_0000);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = command;
    }
}
