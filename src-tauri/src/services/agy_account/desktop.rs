//! Antigravity 桌面版（2.x 起是独立的桌面客户端，旧版 IDE 已改名「Antigravity IDE」）。
//!
//! 桌面版安装包里的 `resources/bin/language_server`（macOS 在 `Contents/Resources/bin/`）和 agy
//! 是同一套代码，以 `--standalone` 启动、自己登录，登录写在和 agy 同一条钥匙串条目里（service
//! `gemini`、account `antigravity`，见 [`super::keychain`]）。所以授权中心切 agy 的号，桌面版下次
//! 启动也是这个号；只是开着的桌面版还用原来的号，续期时还可能把原来的号写回钥匙串，这和开着的
//! agy 一样。
//!
//! 这里只做三件事：找到装在哪、看在不在跑、打开它。不替用户退出桌面版（里面可能有正在跑的
//! 任务；macOS 上用 AppleScript 退出还要用户授权「自动化」），需要切号时由调用方要求用户先退出。
//!
//! 安装位置（2.36 的官方安装包，Windows / Linux 按安装包和 electron-builder 的默认值推断，未实测）：
//! - macOS：`/Applications` 或 `~/Applications` 下的 `Antigravity.app`。
//! - Windows：NSIS 安装包，按用户装在 `%LOCALAPPDATA%\Programs\Antigravity`，按机器装在
//!   `%ProgramFiles%\Antigravity`，主程序 `Antigravity.exe`。
//! - Linux：`.deb` 装在 `/opt/Antigravity`，主程序 `antigravity`；AppImage 只有一个文件，在
//!   `~/Applications`、`~/.local/bin`、`~/Downloads` 里按文件名找。Flatpak 版 CC Switch 看不到
//!   `/opt`，也启动不了沙盒外的程序，不支持。

use std::path::{Path, PathBuf};

use crate::error::AppError;

/// 桌面版的 bundle id。
#[cfg(target_os = "macos")]
const MAC_BUNDLE_ID: &str = "com.google.antigravity";

#[cfg(target_os = "macos")]
const MAC_BUNDLE: &str = "Antigravity.app";

/// 安装包 `resources/bin/` 下的语言服务。旧版 IDE 的语言服务在扩展目录里，没有这个文件。
const LANGUAGE_SERVER: &str = if cfg!(windows) {
    "language_server.exe"
} else {
    "language_server"
};

/// 一个可能的安装位置：`resources` 下有语言服务、`launch` 也在，才算装了。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    resources: PathBuf,
    /// 打开时运行的东西：macOS 是 `.app`，其他平台是主程序
    launch: PathBuf,
}

impl Candidate {
    fn is_installed(&self) -> bool {
        has_language_server(&self.resources) && self.launch.exists()
    }
}

fn has_language_server(resources: &Path) -> bool {
    resources.join("bin").join(LANGUAGE_SERVER).is_file()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_bundle(bundle: PathBuf) -> Candidate {
    Candidate {
        resources: bundle.join("Contents").join("Resources"),
        launch: bundle,
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn install_dir(dir: PathBuf, exe: &str) -> Candidate {
    Candidate {
        resources: dir.join("resources"),
        launch: dir.join(exe),
    }
}

/// 这台电脑能不能用「打开桌面版」。
pub fn supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        !Path::new("/.flatpak-info").is_file()
    }
    #[cfg(not(target_os = "linux"))]
    {
        cfg!(any(target_os = "macos", windows))
    }
}

/// 打开桌面版时运行的路径（macOS 是 `.app`）。没装、或装的是不带语言服务的旧版 IDE 时为 `None`。
pub fn app_path() -> Option<PathBuf> {
    if !supported() {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        find_installed(&candidates()).or_else(|| find_appimage(&appimage_dirs()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        find_installed(&candidates())
    }
}

fn find_installed(candidates: &[Candidate]) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|candidate| candidate.is_installed())
        .map(|candidate| candidate.launch.clone())
}

#[cfg(target_os = "macos")]
fn candidates() -> Vec<Candidate> {
    [
        PathBuf::from("/Applications"),
        crate::config::get_home_dir().join("Applications"),
    ]
    .into_iter()
    .map(|dir| mac_bundle(dir.join(MAC_BUNDLE)))
    .collect()
}

#[cfg(windows)]
fn candidates() -> Vec<Candidate> {
    let mut dirs = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Programs").join("Antigravity"));
    }
    for var in ["ProgramW6432", "ProgramFiles"] {
        if let Some(program_files) = std::env::var_os(var) {
            let dir = PathBuf::from(program_files).join("Antigravity");
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs.into_iter()
        .map(|dir| install_dir(dir, "Antigravity.exe"))
        .collect()
}

#[cfg(target_os = "linux")]
fn candidates() -> Vec<Candidate> {
    [
        "/opt/Antigravity",
        "/opt/antigravity",
        "/usr/lib/antigravity",
    ]
    .into_iter()
    .map(|dir| install_dir(PathBuf::from(dir), "antigravity"))
    .collect()
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn candidates() -> Vec<Candidate> {
    Vec::new()
}

#[cfg(target_os = "linux")]
fn appimage_dirs() -> Vec<PathBuf> {
    let home = crate::config::get_home_dir();
    vec![
        home.join("Applications"),
        home.join(".local").join("bin"),
        home.join("Downloads"),
    ]
}

/// 按顺序在这些文件夹里找桌面版的 AppImage；一个文件夹里有好几个时取最近修改的那个。
/// AppImage 是单个文件，看不到包里的语言服务，只能按文件名认（见 [`is_appimage_name`]）。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn find_appimage(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter(|entry| entry.file_name().to_str().is_some_and(is_appimage_name))
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                (metadata.is_file() && is_executable(&metadata))
                    .then(|| (metadata.modified().ok(), entry.path()))
            })
            .max()
            .map(|(_, path)| path)
    })
}

/// `Antigravity` 开头、`.AppImage` 结尾（不分大小写），`Antigravity IDE` / `antigravity-ide` 不算。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_appimage_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("antigravity")
        .and_then(|rest| rest.strip_suffix(".appimage"))
    else {
        return false;
    };
    !rest
        .trim_start_matches([' ', '-', '_', '.'])
        .starts_with("ide")
}

#[cfg(unix)]
fn is_executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &std::fs::Metadata) -> bool {
    true
}

/// 桌面版有没有在跑。主进程退出后语言服务可能还会多留一会儿，它还拿着原来的登录，也算。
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
                .any(|line| is_mac_desktop_process(line))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| {
                tasklist_has(&String::from_utf8_lossy(&output.stdout), "Antigravity.exe")
            })
    }
    #[cfg(target_os = "linux")]
    {
        proc_exes().iter().any(|exe| is_desktop_exe(exe))
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    {
        false
    }
}

/// macOS `ps -axo comm=` 的一行是不是桌面版的进程：路径里有一段正好叫 `Antigravity.app`
/// （`Antigravity IDE.app`、`Antigravity Insiders.app` 不算）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_mac_desktop_process(line: &str) -> bool {
    Path::new(line.trim())
        .components()
        .any(|part| part.as_os_str() == "Antigravity.app")
}

/// `tasklist /FO CSV /NH` 的输出里有没有这个映像名（不分大小写）。旧版 IDE 现在叫
/// `Antigravity IDE.exe`，不会混进来。
#[cfg_attr(not(windows), allow(dead_code))]
fn tasklist_has(output: &str, image: &str) -> bool {
    output.lines().any(|line| {
        line.trim_start_matches('"')
            .split('"')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case(image))
    })
}

/// 本用户能读到的所有进程的可执行文件（`/proc/<pid>/exe`）。
#[cfg(target_os = "linux")]
fn proc_exes() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .filter_map(|entry| std::fs::read_link(entry.path().join("exe")).ok())
        .collect()
}

/// Linux 上这个可执行文件是不是桌面版的进程：往上三层以内有一层带着
/// `resources/bin/language_server`。主进程和 Electron 子进程在安装目录（或 AppImage 的挂载
/// 目录）下，语言服务自己就在 `resources/bin/` 里；旧版 IDE 没有这个文件。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_desktop_exe(exe: &Path) -> bool {
    exe.ancestors()
        .skip(1)
        .take(3)
        .any(|dir| has_language_server(&dir.join("resources")))
}

/// 打开桌面版；已经开着时只是切到前台（桌面版只允许一个实例，再启动会唤起已开的窗口）。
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
        spawn_detached(app)
    }
}

#[cfg(not(target_os = "macos"))]
fn spawn_detached(exe: &Path) -> Result<(), AppError> {
    use std::process::{Command, Stdio};

    let mut command = Command::new(exe);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // 和「添加账号」打开的 agy 一样走官方登录：CC Switch 进程环境里残留的 Key 会让语言服务
        // 改走 Key 模式（macOS 经 `open` 启动，不继承这个环境）
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_GEMINI_BASE_URL");
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // 不和 CC Switch 同一个进程组：发给 CC Switch 的信号不会带走桌面版
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| AppError::io(exe, error))?;
    // 收掉退出的子进程，免得留下僵尸进程
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn unsupported_error() -> AppError {
    AppError::localized(
        "agy.desktop.unsupported_platform",
        "这里不能从 CC Switch 打开 Antigravity 桌面版：只支持 macOS、Windows 和 Linux，Flatpak 版 CC Switch 不支持",
        "Opening the Antigravity desktop app from CC Switch isn't available here: it works on macOS, Windows and Linux, but not in the Flatpak build of CC Switch",
    )
}

pub fn not_installed_error() -> AppError {
    let (zh, en) = if cfg!(windows) {
        (
            "没有找到 Antigravity 桌面版：请先用官方安装包安装（默认装在 %LOCALAPPDATA%\\Programs\\Antigravity）",
            "The Antigravity desktop app was not found. Install it with the official installer first (default location: %LOCALAPPDATA%\\Programs\\Antigravity).",
        )
    } else if cfg!(target_os = "linux") {
        (
            "没有找到 Antigravity 桌面版：请先装官方 .deb（装在 /opt/Antigravity），或把 Antigravity.AppImage 放进 ~/Applications 并加上可执行权限",
            "The Antigravity desktop app was not found. Install the official .deb (it goes to /opt/Antigravity), or put an executable Antigravity.AppImage in ~/Applications.",
        )
    } else {
        (
            "没有找到 Antigravity 桌面版：请先把 Antigravity.app 装到「应用程序」文件夹",
            "The Antigravity desktop app was not found. Install Antigravity.app in the Applications folder first.",
        )
    };
    AppError::localized("agy.desktop.not_installed", zh, en)
}

pub fn running_error() -> AppError {
    let (zh, en) = if cfg!(target_os = "macos") {
        (
            "Antigravity 桌面版正在运行：开着的桌面版还用原来的账号，还可能把原来的账号写回去。请先退出它（⌘Q），再打开。",
            "The Antigravity desktop app is running. It keeps using the previous account and may write it back, so quit it first (⌘Q), then open it again.",
        )
    } else {
        (
            "Antigravity 桌面版正在运行：开着的桌面版还用原来的账号，还可能把原来的账号写回去。请先完全退出它，再打开。",
            "The Antigravity desktop app is running. It keeps using the previous account and may write it back, so quit it completely first, then open it again.",
        )
    };
    AppError::localized("agy.desktop.running", zh, en)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 在 `root` 下建一个安装目录：`resources/bin/` 里放不放语言服务，`launch` 那个文件建不建。
    fn install(root: &Path, with_language_server: bool) -> Candidate {
        let candidate = install_dir(root.to_path_buf(), "antigravity");
        let bin = candidate.resources.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        if with_language_server {
            std::fs::write(bin.join(LANGUAGE_SERVER), b"").unwrap();
        }
        std::fs::write(&candidate.launch, b"").unwrap();
        candidate
    }

    #[test]
    fn finds_the_first_install_with_the_agy_language_server() {
        let temp = tempfile::tempdir().unwrap();
        let old_ide = install(&temp.path().join("old-ide"), false);
        let desktop = install(&temp.path().join("desktop"), true);
        let missing = install_dir(temp.path().join("missing"), "antigravity");

        assert_eq!(
            find_installed(&[missing.clone(), old_ide.clone(), desktop.clone()]),
            Some(desktop.launch)
        );
        assert_eq!(find_installed(&[old_ide, missing]), None);
    }

    #[test]
    fn requires_the_program_next_to_the_language_server() {
        let temp = tempfile::tempdir().unwrap();
        let desktop = install(temp.path(), true);
        std::fs::remove_file(&desktop.launch).unwrap();
        assert_eq!(find_installed(&[desktop]), None);
    }

    #[test]
    fn mac_bundles_keep_the_language_server_under_contents_resources() {
        let temp = tempfile::tempdir().unwrap();
        let bundle = temp.path().join("Antigravity.app");
        let candidate = mac_bundle(bundle.clone());
        assert_eq!(
            candidate.resources,
            bundle.join("Contents").join("Resources")
        );
        std::fs::create_dir_all(candidate.resources.join("bin")).unwrap();
        assert_eq!(find_installed(std::slice::from_ref(&candidate)), None);
        std::fs::write(candidate.resources.join("bin").join(LANGUAGE_SERVER), b"").unwrap();
        assert_eq!(find_installed(&[candidate]), Some(bundle));
    }

    #[test]
    fn matches_only_processes_inside_antigravity_app_on_macos() {
        assert!(is_mac_desktop_process(
            "/Applications/Antigravity.app/Contents/MacOS/Antigravity"
        ));
        assert!(is_mac_desktop_process(
            "  /Users/me/Applications/Antigravity.app/Contents/Resources/bin/language_server"
        ));
        assert!(!is_mac_desktop_process(
            "/Applications/Antigravity Insiders.app/Contents/MacOS/Antigravity"
        ));
        assert!(!is_mac_desktop_process(
            "/Applications/Antigravity IDE.app/Contents/MacOS/Electron"
        ));
        assert!(!is_mac_desktop_process(
            "/Applications/Gemini.app/Contents/Helpers/agy"
        ));
        assert!(!is_mac_desktop_process("/Users/me/.local/bin/agy"));
    }

    #[test]
    fn reads_image_names_from_tasklist_csv() {
        let output = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\
                      \"Antigravity IDE.exe\",\"4100\",\"Console\",\"1\",\"90,000 K\"\r\n\
                      \"agy.exe\",\"4200\",\"Console\",\"1\",\"20,000 K\"\r\n";
        assert!(!tasklist_has(output, "Antigravity.exe"));
        let running = format!("{output}\"antigravity.EXE\",\"4300\",\"Console\",\"1\",\"1 K\"\r\n");
        assert!(tasklist_has(&running, "Antigravity.exe"));
        assert!(!tasklist_has("", "Antigravity.exe"));
    }

    #[test]
    fn linux_processes_count_when_they_sit_next_to_the_language_server() {
        let temp = tempfile::tempdir().unwrap();
        let desktop = install(&temp.path().join("opt").join("Antigravity"), true);
        let root = desktop.launch.parent().unwrap().to_path_buf();
        let old_ide = install(
            &temp.path().join("usr").join("share").join("antigravity"),
            false,
        );

        // 主程序、语言服务自己、AppImage 挂载目录里的进程
        assert!(is_desktop_exe(&desktop.launch));
        assert!(is_desktop_exe(
            &desktop.resources.join("bin").join(LANGUAGE_SERVER)
        ));
        assert!(is_desktop_exe(&root.join("chrome_crashpad_handler")));
        // 旧版 IDE、别的程序
        assert!(!is_desktop_exe(&old_ide.launch));
        assert!(!is_desktop_exe(
            &temp.path().join("usr").join("bin").join("python3")
        ));
    }

    #[test]
    fn appimage_names() {
        for name in [
            "Antigravity.AppImage",
            "antigravity.appimage",
            "Antigravity-2.36.0-x86_64.AppImage",
            "Antigravity_8f1c.AppImage",
        ] {
            assert!(is_appimage_name(name), "{name}");
        }
        for name in [
            "Antigravity IDE.AppImage",
            "antigravity-ide-1.20.AppImage",
            "Antigravity.deb",
            "Antigravity.AppImage.part",
            "MyAntigravity.AppImage",
        ] {
            assert!(!is_appimage_name(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn picks_an_executable_appimage_from_the_first_folder_that_has_one() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let applications = temp.path().join("Applications");
        let downloads = temp.path().join("Downloads");
        std::fs::create_dir_all(&applications).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        let make = |path: &Path, mode: u32| {
            std::fs::write(path, b"").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };

        // 没有可执行权限的不算
        make(&applications.join("Antigravity.AppImage"), 0o644);
        make(&downloads.join("Antigravity-x86_64.AppImage"), 0o755);
        let dirs = [applications.clone(), downloads.clone()];
        assert_eq!(
            find_appimage(&dirs),
            Some(downloads.join("Antigravity-x86_64.AppImage"))
        );

        make(&applications.join("Antigravity.AppImage"), 0o755);
        assert_eq!(
            find_appimage(&dirs),
            Some(applications.join("Antigravity.AppImage"))
        );
        assert_eq!(find_appimage(&[temp.path().join("missing")]), None);
    }
}
