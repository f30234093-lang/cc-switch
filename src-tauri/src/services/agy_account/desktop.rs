//! Antigravity 桌面版（`Antigravity.app`，2.x 起是独立的桌面客户端）。
//!
//! 桌面版的 `Contents/Resources/bin/language_server` 和 agy 是同一套代码，以 `--standalone`
//! 启动、自己登录，登录写在和 agy 同一条钥匙串条目里（service `gemini`、account
//! `antigravity`，见 [`super::keychain`]）。所以授权中心切 agy 的号，桌面版下次启动也是这个号；
//! 只是开着的桌面版还用原来的号，续期时还可能把原来的号写回钥匙串，这和开着的 agy 一样。
//!
//! 这里只做三件事：找到装在哪、看在不在跑、打开它。不替用户退出桌面版（里面可能有正在跑的
//! 任务；用 AppleScript 退出还要用户授权「自动化」），需要切号时由调用方要求用户先退出。
//! 只支持 macOS：Windows / Linux 版的安装位置没有核实过。

use std::path::{Path, PathBuf};

use crate::error::AppError;

/// 桌面版的 bundle id。
#[cfg(target_os = "macos")]
const MAC_BUNDLE_ID: &str = "com.google.antigravity";

const APP_BUNDLE: &str = "Antigravity.app";

/// 这台电脑能不能用「打开桌面版」。
pub fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 装在哪：`/Applications` 优先，其次 `~/Applications`。没装，或装的是不带 agy 语言服务的
/// 旧版（1.x 的 IDE 不用这条钥匙串登录）时为 `None`。
pub fn app_path() -> Option<PathBuf> {
    if !supported() {
        return None;
    }
    find_app(&candidate_paths())
}

fn candidate_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/Applications").join(APP_BUNDLE),
        crate::config::get_home_dir()
            .join("Applications")
            .join(APP_BUNDLE),
    ]
}

fn find_app(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|path| is_agy_desktop_bundle(path))
        .cloned()
}

/// 应用包里有和 agy 共用登录的语言服务，才算桌面版。
fn is_agy_desktop_bundle(path: &Path) -> bool {
    path.join("Contents")
        .join("Resources")
        .join("bin")
        .join("language_server")
        .is_file()
}

/// 桌面版有没有在跑。查 bundle id，再查 `Antigravity.app` 里的进程：主进程退出后语言服务
/// 可能还会多留一会儿，它还拿着原来的登录。
pub fn running() -> bool {
    #[cfg(target_os = "macos")]
    {
        let by_bundle = std::process::Command::new("lsappinfo")
            .args(["find", &format!("bundleid={MAC_BUNDLE_ID}")])
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| !String::from_utf8_lossy(&output.stdout).trim().is_empty());
        by_bundle
            || super::ps_lines()
                .iter()
                .any(|line| is_desktop_process(line))
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// `ps` 的一行是不是桌面版的进程：路径里有一段正好叫 `Antigravity.app`（别把
/// `Antigravity Insiders.app` 这类名字算进去）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_desktop_process(line: &str) -> bool {
    Path::new(line.trim())
        .components()
        .any(|part| part.as_os_str() == APP_BUNDLE)
}

/// 打开桌面版；已经开着时只是切到前台。
pub fn launch(app: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open")
            .arg(app)
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|error| AppError::io(app, error))?;
        if status.success() {
            return Ok(());
        }
        Err(AppError::localized(
            "agy.desktop.launch_failed",
            format!("无法打开 Antigravity 桌面版（open 退出码 {status}）"),
            format!("Could not open the Antigravity desktop app (open exited with {status})"),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err(unsupported_error())
    }
}

pub fn unsupported_error() -> AppError {
    AppError::localized(
        "agy.desktop.unsupported_platform",
        "从 CC Switch 打开 Antigravity 桌面版目前只支持 macOS",
        "Opening the Antigravity desktop app from CC Switch is only supported on macOS",
    )
}

pub fn not_installed_error() -> AppError {
    AppError::localized(
        "agy.desktop.not_installed",
        "没有找到 Antigravity 桌面版：请先把 Antigravity.app 装到「应用程序」文件夹",
        "The Antigravity desktop app was not found. Install Antigravity.app in the Applications folder first.",
    )
}

pub fn running_error() -> AppError {
    AppError::localized(
        "agy.desktop.running",
        "Antigravity 桌面版正在运行：开着的桌面版还用原来的账号，还可能把原来的账号写回去。请先退出它（⌘Q），再打开。",
        "The Antigravity desktop app is running. It keeps using the previous account and may write it back, so quit it first (⌘Q), then open it again.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(root: &Path, with_language_server: bool) -> PathBuf {
        let app = root.join(APP_BUNDLE);
        let bin = app.join("Contents").join("Resources").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        if with_language_server {
            std::fs::write(bin.join("language_server"), b"").unwrap();
        }
        app
    }

    #[test]
    fn finds_the_first_bundle_with_the_agy_language_server() {
        let temp = tempfile::tempdir().unwrap();
        let system = temp.path().join("system");
        let user = temp.path().join("user");
        let old_ide = bundle(&system, false);
        let desktop = bundle(&user, true);

        assert_eq!(find_app(&[old_ide.clone(), desktop.clone()]), Some(desktop));
        assert_eq!(find_app(&[old_ide]), None);
        assert_eq!(find_app(&[temp.path().join("missing.app")]), None);
    }

    #[test]
    fn matches_only_processes_inside_antigravity_app() {
        assert!(is_desktop_process(
            "/Applications/Antigravity.app/Contents/MacOS/Antigravity"
        ));
        assert!(is_desktop_process(
            "  /Users/me/Applications/Antigravity.app/Contents/Resources/bin/language_server"
        ));
        assert!(!is_desktop_process(
            "/Applications/Antigravity Insiders.app/Contents/MacOS/Antigravity"
        ));
        assert!(!is_desktop_process(
            "/Applications/Gemini.app/Contents/Helpers/agy"
        ));
        assert!(!is_desktop_process("/Users/me/.local/bin/agy"));
    }
}
