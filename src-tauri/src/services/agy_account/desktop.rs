//! 从 Antigravity 卡片打开桌面端（CC Switch 定制功能，上游没有）。
//!
//! 上游把 Antigravity 做成了切换式应用：启用哪张卡，就把它的网关写进
//! `~/.gemini/config/config.json`（官方卡清掉网关块，回到 Google 登录），CLI 和桌面端都读这个
//! 文件，桌面端只在启动时读。所以「用这张卡打开桌面端」就是：这张卡不在用时先按上游的切换
//! 启用它（官方卡绑了号还会换登录），再打开桌面端；它已经在用就只是打开或切到前台。桌面端只能
//! 开一个，开着时要换卡或换号就请用户先退出，免得开着的桌面端还用原来的配置和账号。
//!
//! 安装位置先用上游的检测（`agy_config::desktop_launch_target`：macOS 的 `.app`、Windows 的
//! 卸载注册表和默认位置、Linux 的几个固定路径）。Linux 官方只发 tar.gz，用户解压到哪都有可能，
//! 上游找不到时再按 [`linux_app_path`] 找：`.desktop` 启动项、PATH、常见的解压位置、AppImage。
//! Ubuntu 24.04 起普通程序不能用 user namespace，这时 `chrome-sandbox` 不是 root 的 4755 就
//! 一启动就中止，见 [`misconfigured_sandbox`]。Flatpak 版 CC Switch 看不到 `/opt`，也启动不了
//! 沙盒外的程序，不支持。
//!
//! 上游没有「桌面端在不在跑」的检测，[`running`] 是这里自己的。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::app_config::AppType;
use crate::error::AppError;
use crate::services::agy_account::AgyAccountManager;
use crate::services::provider::agy_direct;
use crate::store::AppState;

/// 桌面版的 bundle id。
#[cfg(target_os = "macos")]
const MAC_BUNDLE_ID: &str = "com.google.antigravity";

/// 安装包 `resources/bin/` 下的语言服务。旧版 IDE 的语言服务在扩展目录里，没有这个文件。
const LANGUAGE_SERVER: &str = if cfg!(windows) {
    "language_server.exe"
} else {
    "language_server"
};

/// 一个可能的安装位置：`resources` 下有语言服务、`launch` 也在，才算装了。只在 Linux 上找
/// 解压出来的桌面端时用。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    resources: PathBuf,
    /// 主程序
    launch: PathBuf,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Candidate {
    fn is_installed(&self) -> bool {
        has_language_server(&self.resources) && self.launch.exists()
    }
}

/// 安装包 `resources/bin/` 下有语言服务。旧版 IDE 的语言服务在扩展目录里，没有这个文件。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn has_language_server(resources: &Path) -> bool {
    resources.join("bin").join(LANGUAGE_SERVER).is_file()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

/// 打开桌面端时运行的路径（macOS 是 `.app`）。没装、只找到用户数据目录（不知道装在哪）、
/// 或装的是旧版 IDE 时为 `None`，卡片上就不出「打开桌面端」。
pub fn app_path() -> Option<PathBuf> {
    if !supported() {
        return None;
    }
    crate::agy_config::desktop_launch_target().or_else(fallback_app_path)
}

#[cfg(target_os = "linux")]
fn fallback_app_path() -> Option<PathBuf> {
    linux_app_path()
}

#[cfg(not(target_os = "linux"))]
fn fallback_app_path() -> Option<PathBuf> {
    None
}

/// Linux 上按这个顺序找，取第一个找到的：
/// 1. 用户点的启动项：名字里带 `antigravity` 的 `.desktop` 的 `Exec=`，再是 PATH 上的
///    `antigravity`，顺着软链接找到主程序（主程序旁边要有 `resources/bin/language_server`，旧版
///    IDE 的启动项因此不算）；
/// 2. 常见的解压位置下以 `Antigravity` 开头的文件夹（见 [`unpack_parents`]）；
/// 3. AppImage。
#[cfg(target_os = "linux")]
fn linux_app_path() -> Option<PathBuf> {
    let path = search_path();
    desktop_entry_files(&applications_dirs())
        .iter()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .filter_map(|contents| desktop_entry_program(&contents))
        .filter_map(|program| resolve_program(&program, &path))
        .chain(path.iter().map(|dir| dir.join("antigravity")))
        .find_map(|program| install_of_program(&program))
        .or_else(|| find_unpacked(&unpack_parents()))
        .or_else(|| find_appimage(&appimage_dirs()))
}

/// 下载文件夹：`~/Downloads`，加上 `user-dirs.dirs` 里本地化的那个（中文桌面是 `~/下载`）。
#[cfg(target_os = "linux")]
fn download_dirs(home: &Path) -> Vec<PathBuf> {
    let mut found = vec![home.join("Downloads")];
    if let Some(dir) = dirs::download_dir() {
        push_unique(&mut found, dir);
    }
    found
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

/// tar.gz 常被解压到的地方，按先系统、后家目录的顺序。
#[cfg(target_os = "linux")]
fn unpack_parents() -> Vec<PathBuf> {
    let home = crate::config::get_home_dir();
    let mut parents = vec![
        PathBuf::from("/opt"),
        PathBuf::from("/usr/lib"),
        home.join("Applications"),
        home.join(".local").join("opt"),
        home.join(".local").join("share"),
        home.join("opt"),
        home.clone(),
    ];
    for dir in download_dirs(&home) {
        push_unique(&mut parents, dir);
    }
    parents
}

#[cfg(target_os = "linux")]
fn appimage_dirs() -> Vec<PathBuf> {
    let home = crate::config::get_home_dir();
    let mut found = vec![home.join("Applications"), home.join(".local").join("bin")];
    for dir in download_dirs(&home) {
        push_unique(&mut found, dir);
    }
    found
}

/// 找 `.desktop` 的文件夹：`$XDG_DATA_HOME`（默认 `~/.local/share`）在前，再是 `$XDG_DATA_DIRS`
/// （默认 `/usr/local/share:/usr/share`），各自下面的 `applications`。
#[cfg(target_os = "linux")]
fn applications_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::config::get_home_dir().join(".local").join("share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    let mut found = Vec::new();
    for dir in std::iter::once(data_home).chain(
        data_dirs
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from),
    ) {
        push_unique(&mut found, dir.join("applications"));
    }
    found
}

/// 找程序用的 PATH。从桌面打开的 CC Switch 的 PATH 里常常没有 `~/.local/bin`，补上它和
/// `/usr/local/bin`、`/usr/bin`。
#[cfg(target_os = "linux")]
fn search_path() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path).filter(|dir| dir.is_absolute()) {
            push_unique(&mut found, dir);
        }
    }
    for dir in [
        crate::config::get_home_dir().join(".local").join("bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ] {
        push_unique(&mut found, dir);
    }
    found
}

/// 这些文件夹里文件名带 `antigravity`（不分大小写）的 `.desktop`，每个文件夹内按文件名排。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_entry_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter()
        .flat_map(|dir| {
            let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_ascii_lowercase)
                        .is_some_and(|name| {
                            name.ends_with(".desktop") && name.contains("antigravity")
                        })
                })
                .collect();
            files.sort();
            files
        })
        .collect()
}

/// `.desktop` 里 `[Desktop Entry]` 一节的 `Exec=` 要运行的程序（不看 `[Desktop Action …]`）。
/// 开头的 `env` 和它后面的 `变量=值`、选项跳过。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn desktop_entry_program(contents: &str) -> Option<PathBuf> {
    let mut in_entry = false;
    for line in contents.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        let Some(value) = in_entry
            .then(|| line.strip_prefix("Exec"))
            .flatten()
            .and_then(|rest| rest.trim_start().strip_prefix('='))
        else {
            continue;
        };
        let args = exec_args(value.trim());
        let mut args = args.iter().peekable();
        if args.peek().is_some_and(|first| {
            Path::new(first.as_str()).file_name() == Some(std::ffi::OsStr::new("env"))
        }) {
            args.next();
            while let Some(arg) = args.next_if(|arg| arg.starts_with('-') || arg.contains('=')) {
                // `-u 变量`、`-C 文件夹` 的参数是下一个词
                if matches!(arg.as_str(), "-u" | "--unset" | "-C" | "--chdir") {
                    args.next();
                }
            }
        }
        return args.next().map(PathBuf::from);
    }
    None
}

/// 按 Desktop Entry 规范切 `Exec=` 的值：空白分隔，双引号里可以有空格，引号里的 `\` 转义下一个字符。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn exec_args(value: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut in_quotes = false;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                in_token = true;
            }
            '\\' if in_quotes => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !in_quotes => {
                if in_token {
                    args.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }
    if in_token {
        args.push(current);
    }
    args
}

/// `Exec=` 里的程序：绝对路径原样用，光一个名字时在 `path` 里找，其他（相对路径）不认。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn resolve_program(program: &Path, path: &[PathBuf]) -> Option<PathBuf> {
    if program.is_absolute() {
        return Some(program.to_path_buf());
    }
    if program.components().count() != 1 {
        return None;
    }
    path.iter()
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

/// 顺着软链接找到真正的主程序；它旁边有 `resources/bin/language_server` 才是桌面版。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn install_of_program(program: &Path) -> Option<PathBuf> {
    let exe = std::fs::canonicalize(program).ok()?;
    let dir = exe.parent()?;
    (exe.is_file() && has_language_server(&dir.join("resources"))).then_some(exe)
}

/// 按顺序在这些文件夹下找解压出来的桌面版（名字见 [`is_desktop_app_name`]，比如
/// `Antigravity-x64`）；一个文件夹下有好几份时取主程序最近修改的那份。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn find_unpacked(parents: &[PathBuf]) -> Option<PathBuf> {
    parents.iter().find_map(|parent| {
        std::fs::read_dir(parent)
            .ok()?
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| is_desktop_app_name(&name.to_ascii_lowercase()))
            })
            .map(|entry| install_dir(entry.path(), "antigravity"))
            .filter(Candidate::is_installed)
            .map(|candidate| {
                let modified = std::fs::metadata(&candidate.launch)
                    .and_then(|metadata| metadata.modified())
                    .ok();
                (modified, candidate.launch)
            })
            .max()
            .map(|(_, launch)| launch)
    })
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
    name.to_ascii_lowercase()
        .strip_suffix(".appimage")
        .is_some_and(is_desktop_app_name)
}

/// 小写的名字以 `antigravity` 开头、后面接的不是 `ide`：`antigravity`、`antigravity-x64`、
/// `antigravity_2.36.0` 算，`antigravity ide`、`antigravity-ide` 不算。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_desktop_app_name(lower: &str) -> bool {
    lower.strip_prefix("antigravity").is_some_and(|rest| {
        !rest
            .trim_start_matches([' ', '-', '_', '.'])
            .starts_with("ide")
    })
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
        by_bundle || ps_lines().iter().any(|line| is_mac_desktop_process(line))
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

#[cfg(target_os = "macos")]
fn ps_lines() -> Vec<String> {
    let Ok(output) = std::process::Command::new("ps")
        .args(["-axo", "comm="])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

// ---------- 用一张卡打开 ----------

/// 「打开桌面端」实际做了什么，界面据此提示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopOpen {
    /// 这张卡本来就在用，直接打开（开着时切到前台）
    Opened,
    /// 先启用了这张卡（或换到它绑定的账号），再打开
    Switched,
}

/// 要换什么才能用这张卡打开桌面端。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    None,
    /// 这张卡不在用：按上游的切换启用它
    Card,
    /// 这张官方卡在用，但共用的登录不是它绑定的号
    Account,
}

/// 开着的桌面端只在启动时读配置，换卡、换号都要它先退出；什么都不用换时打开就是切到前台。
fn plan(change: Change, desktop_running: bool) -> Result<Change, ()> {
    if change != Change::None && desktop_running {
        Err(())
    } else {
        Ok(change)
    }
}

/// 用这张卡打开 Antigravity 桌面版（阻塞，放在阻塞线程里调）。
pub(crate) fn open_for_provider(
    state: &AppState,
    accounts: &AgyAccountManager,
    provider_id: &str,
) -> Result<DesktopOpen, AppError> {
    if !supported() {
        return Err(unsupported_error());
    }
    let app_type = AppType::Agy;
    let app = app_path().ok_or_else(not_installed_error)?;
    let provider = state
        .db
        .get_provider_by_id(provider_id, &app_type)?
        .ok_or_else(|| AppError::Message(format!("供应商 {provider_id} 不存在")))?;
    let in_use = crate::mode::current::provider_for(
        &state.db,
        &app_type,
        crate::mode::current::Purpose::InUse,
    )?;
    let change = if in_use.as_deref() != Some(provider_id) {
        Change::Card
    } else if tauri::async_runtime::block_on(needs_account_switch(accounts, &provider)) {
        Change::Account
    } else {
        Change::None
    };
    let change = plan(change, change != Change::None && running())
        .map_err(|_| quit_to_switch_error(&provider.name))?;
    match change {
        Change::Card => {
            agy_direct::switch_with_login(state, accounts, provider_id)?;
        }
        Change::Account => {
            tauri::async_runtime::block_on(agy_direct::switch_to_bound_account(
                accounts, &provider,
            ))?;
        }
        Change::None => {}
    }
    launch(&app)?;
    Ok(if change == Change::None {
        DesktopOpen::Opened
    } else {
        DesktopOpen::Switched
    })
}

/// 在用的官方卡绑了授权中心里的号，而共用的登录现在不是它。绑的号不在这台电脑上时不算
/// （交给用户去授权中心处理，这里照常打开）。
async fn needs_account_switch(
    accounts: &AgyAccountManager,
    provider: &crate::provider::Provider,
) -> bool {
    let Some(account_id) = agy_direct::bound_account_id(provider)
        .filter(|_| crate::services::agy_account::keychain::supported())
    else {
        return false;
    };
    let known = accounts
        .list()
        .await
        .iter()
        .any(|account| account.id == account_id);
    known && accounts.current_account_id().await.as_deref() != Some(account_id.as_str())
}

/// 启动前清掉的变量：`AGY_LLM_GATEWAY_*` 会按字段盖过 `config.json` 里当前卡的网关，CC Switch
/// 自己的环境里要是有（比如从 export 过的终端启动），桌面端就不跟着切换走了。
const CLEARED_ENV: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_GEMINI_BASE_URL",
    "AGY_LLM_GATEWAY_URL",
    "AGY_LLM_GATEWAY_API_KEY",
    "AGY_LLM_GATEWAY_HEADERS",
    "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
    "AGY_LLM_GATEWAY_MODELS",
    "AGY_LLM_GATEWAY_TIER_PRO",
    "AGY_LLM_GATEWAY_TIER_FLASH",
    "AGY_LLM_GATEWAY_TIER_FLASH_LITE",
    "AGY_LLM_GATEWAY_PROXY_URL",
    "AGY_LLM_GATEWAY_CA_CERT",
    "AGY_LLM_GATEWAY_CLIENT_CERT",
    "AGY_LLM_GATEWAY_CLIENT_KEY",
];

/// 打开桌面端；已经开着时只是切到前台（它只能开一个）。macOS 交给 `open`（LaunchServices
/// 不把 CC Switch 的环境变量交给它），其他平台直接起主程序。
pub fn launch(app: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open")
            .arg(app)
            .stdin(Stdio::null())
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
        spawn(app)
    }
}

/// 不经终端直接起桌面端的主程序，先清掉 [`CLEARED_ENV`]。
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn spawn(exe: &Path) -> Result<(), AppError> {
    let mut command = Command::new(exe);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for var in CLEARED_ENV {
        command.env_remove(var);
    }
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // 不和 CC Switch 同一个进程组：发给 CC Switch 的信号不会带走桌面端
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| AppError::io(exe, error))?;
    #[cfg(target_os = "linux")]
    {
        // 上游找到的常是 /usr/bin 下的软链接，沙盒程序在真正的安装目录里
        let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
        if let Some(sandbox) = misconfigured_sandbox(&real) {
            // 沙盒不对时 Chromium 一启动就中止，用户点了什么也看不到；等一小会儿，马上退出了就说
            // 原因。有 AppArmor 规则放行时它能正常起来，所以不提前拦。
            if exits_with_failure_within(&mut child, std::time::Duration::from_secs(2)) {
                return Err(sandbox_error(&sandbox));
            }
        }
    }
    // 收掉退出的子进程，免得留下僵尸进程
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// 主程序旁边的 `chrome-sandbox` 没配好、而这台电脑又不让普通程序用 user namespace 时，返回它的
/// 路径。这时 Chromium 只能靠这个 SUID 沙盒，它不是 root 的、带 setuid 位的（官方 tar.gz 里是
/// 0755，解压出来归解压的人），Chromium 就一启动就中止（实测 Ubuntu 26.04 + 2.36.0）。
#[cfg(target_os = "linux")]
fn misconfigured_sandbox(exe: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let sandbox = exe.parent()?.join("chrome-sandbox");
    let metadata = std::fs::metadata(&sandbox).ok()?;
    (!sandbox_helper_ready(metadata.uid(), metadata.mode()) && userns_restricted())
        .then_some(sandbox)
}

/// SUID 沙盒能用：归 root 且带 setuid 位。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn sandbox_helper_ready(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o4000 != 0
}

/// 普通程序不能建 user namespace：Ubuntu 24.04 起 AppArmor 默认这么限制，有的发行版用另外两个开关。
#[cfg(target_os = "linux")]
fn userns_restricted() -> bool {
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .map(|value| value.trim().to_string())
            .ok()
    };
    read("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").as_deref() == Some("1")
        || read("/proc/sys/kernel/unprivileged_userns_clone").as_deref() == Some("0")
        || read("/proc/sys/user/max_user_namespaces").as_deref() == Some("0")
}

/// 在 `within` 之内，子进程是不是已经以失败退出了（退出了就顺手收掉）。
#[cfg(target_os = "linux")]
fn exits_with_failure_within(child: &mut std::process::Child, within: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + within;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return !status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            _ => return false,
        }
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn sandbox_error(sandbox: &Path) -> AppError {
    let path = sandbox.display();
    AppError::localized(
        "agy.desktop.sandbox",
        format!(
            "Antigravity 桌面版一启动就退出了：这台电脑不让普通程序用 user namespace（Ubuntu 24.04 起默认如此），Chromium 的沙盒程序 {path} 就得归 root 所有、权限 4755。请在终端运行 sudo chown root:root \"{path}\" && sudo chmod 4755 \"{path}\"，再打开。"
        ),
        format!(
            "The Antigravity desktop app quit right after starting. This system doesn't let regular programs use user namespaces (the default since Ubuntu 24.04), so Chromium's sandbox helper {path} must be owned by root with mode 4755. Run sudo chown root:root \"{path}\" && sudo chmod 4755 \"{path}\" in a terminal, then open it again."
        ),
    )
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
            "没有找到 Antigravity 桌面版：请从官网下载 Linux 版 tar.gz，解压到 /opt 或 ~/Applications（解出来是 Antigravity-x64 文件夹），或者建一个指向其中 antigravity 的 .desktop 启动项",
            "The Antigravity desktop app was not found. Download the Linux .tar.gz from the official site and extract it into /opt or ~/Applications (it unpacks to an Antigravity-x64 folder), or add a .desktop launcher that runs the antigravity program inside it.",
        )
    } else {
        (
            "没有找到 Antigravity 桌面版：请先把 Antigravity.app 装到「应用程序」文件夹",
            "The Antigravity desktop app was not found. Install Antigravity.app in the Applications folder first.",
        )
    };
    AppError::localized("agy.desktop.not_installed", zh, en)
}

/// 桌面端开着，又要换卡或换号。
pub fn quit_to_switch_error(provider_name: &str) -> AppError {
    let (zh_hint, en_hint) = if cfg!(target_os = "macos") {
        (
            "请先退出它（⌘Q），再点一次",
            "quit it first (⌘Q), then click again",
        )
    } else {
        (
            "请先完全退出它，再点一次",
            "quit it completely first, then click again",
        )
    };
    AppError::localized(
        "agy.desktop.quit_to_switch",
        format!(
            "Antigravity 桌面版正在运行：它只在启动时读取供应商和账号，开着时改用「{provider_name}」不会生效，开着的桌面端还可能把原来的登录写回去。{zh_hint}。"
        ),
        format!(
            "The Antigravity desktop app is running. It reads the provider and account only at startup, so switching to \"{provider_name}\" won't apply while it's open, and it may write the previous sign-in back. To use this card, {en_hint}."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_wait_until_the_desktop_app_is_closed() {
        for change in [Change::Card, Change::Account] {
            assert_eq!(plan(change, false), Ok(change));
            assert_eq!(plan(change, true), Err(()));
        }
        // 什么都不用换：开着时打开就是切到前台
        assert_eq!(plan(Change::None, true), Ok(Change::None));
        assert_eq!(plan(Change::None, false), Ok(Change::None));
    }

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

    #[test]
    fn reads_the_program_from_a_desktop_entry() {
        let entry = "[Desktop Entry]\nName=Antigravity\nTryExec=/nope\nExec=/opt/antigravity/antigravity %U\n\n[Desktop Action new-window]\nExec=/other/antigravity --new-window\n";
        assert_eq!(
            desktop_entry_program(entry),
            Some(PathBuf::from("/opt/antigravity/antigravity"))
        );
        // 只看 [Desktop Entry] 一节
        assert_eq!(
            desktop_entry_program("[Desktop Action x]\nExec=/a/antigravity\n"),
            None
        );
        // 引号里的空格、env 前缀、等号两边的空格、光一个名字
        assert_eq!(
            desktop_entry_program(
                "[Desktop Entry]\nExec = env -u GEMINI_API_KEY ELECTRON_OZONE_PLATFORM_HINT=wayland \"/home/me/My Apps/Antigravity-x64/antigravity\" --flag %U\n"
            ),
            Some(PathBuf::from("/home/me/My Apps/Antigravity-x64/antigravity"))
        );
        assert_eq!(
            desktop_entry_program("[Desktop Entry]\nExec=antigravity %U\n"),
            Some(PathBuf::from("antigravity"))
        );
        assert_eq!(
            desktop_entry_program("[Desktop Entry]\nExecutable=x\n"),
            None
        );
    }

    #[test]
    fn splits_exec_values_like_the_desktop_entry_spec() {
        assert_eq!(
            exec_args(r#""/a b/c" -x "q\"uote" %U"#),
            vec!["/a b/c", "-x", "q\"uote", "%U"]
        );
        assert_eq!(exec_args("  one   two "), vec!["one", "two"]);
        assert_eq!(exec_args(r#""""#), vec![""]);
        assert!(exec_args("   ").is_empty());
    }

    #[test]
    fn resolves_bare_program_names_on_the_search_path() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("antigravity"), b"").unwrap();
        let path = [temp.path().join("empty"), bin.clone()];

        assert_eq!(
            resolve_program(Path::new("antigravity"), &path),
            Some(bin.join("antigravity"))
        );
        assert_eq!(resolve_program(Path::new("missing"), &path), None);
        assert_eq!(resolve_program(Path::new("bin/antigravity"), &path), None);
        // 绝对路径原样用（不管存不存在）；用临时目录拼，Windows 上 `/opt/...` 没有盘符不算绝对路径
        let absolute = temp.path().join("opt").join("antigravity");
        assert_eq!(resolve_program(&absolute, &path), Some(absolute));
    }

    #[cfg(unix)]
    #[test]
    fn follows_launcher_symlinks_to_the_desktop_install() {
        let temp = tempfile::tempdir().unwrap();
        let desktop = install(&temp.path().join("opt").join("antigravity"), true);
        let old_ide = install(&temp.path().join("share").join("antigravity"), false);
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(&desktop.launch, bin.join("antigravity")).unwrap();
        std::os::unix::fs::symlink(&old_ide.launch, bin.join("antigravity-old")).unwrap();

        let resolved = install_of_program(&bin.join("antigravity")).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&desktop.launch).unwrap());
        assert_eq!(install_of_program(&bin.join("antigravity-old")), None);
        assert_eq!(install_of_program(&bin.join("missing")), None);
        // 指到语言服务自己不算：它旁边没有 resources/
        assert_eq!(
            install_of_program(&desktop.resources.join("bin").join(LANGUAGE_SERVER)),
            None
        );
    }

    #[test]
    fn finds_unpacked_tarballs_by_folder_name() {
        let temp = tempfile::tempdir().unwrap();
        let system = temp.path().join("opt");
        let home = temp.path().join("home");
        // 名字不对的、旧版 IDE 的不算
        install(&system.join("antigravity-ide"), true);
        install(&system.join("Antigravity IDE"), true);
        install(&system.join("tools"), true);
        install(&system.join("antigravity-old"), false);
        let parents = [system.clone(), home.clone(), temp.path().join("missing")];
        assert_eq!(find_unpacked(&parents), None);

        let in_home = install(&home.join("Antigravity-x64"), true);
        assert_eq!(find_unpacked(&parents), Some(in_home.launch));
        // 前面的文件夹先
        let in_opt = install(&system.join("Antigravity-arm64"), true);
        assert_eq!(find_unpacked(&parents), Some(in_opt.launch));
    }

    #[test]
    fn desktop_app_names() {
        for name in [
            "antigravity",
            "antigravity-x64",
            "antigravity_2.36.0",
            "antigravity-arm64",
        ] {
            assert!(is_desktop_app_name(name), "{name}");
        }
        for name in [
            "antigravity ide",
            "antigravity-ide",
            "antigravity.ide",
            "my-antigravity",
            "agy",
        ] {
            assert!(!is_desktop_app_name(name), "{name}");
        }
    }

    #[test]
    fn lists_only_antigravity_desktop_entries() {
        let temp = tempfile::tempdir().unwrap();
        let user = temp.path().join("user");
        let system = temp.path().join("system");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        for file in [
            "b-Antigravity.desktop",
            "antigravity.desktop",
            "code.desktop",
            "antigravity.png",
        ] {
            std::fs::write(user.join(file), b"").unwrap();
        }
        std::fs::write(system.join("google-antigravity.desktop"), b"").unwrap();

        assert_eq!(
            desktop_entry_files(&[user.clone(), temp.path().join("missing"), system.clone()]),
            vec![
                user.join("antigravity.desktop"),
                user.join("b-Antigravity.desktop"),
                system.join("google-antigravity.desktop"),
            ]
        );
    }

    #[test]
    fn suid_sandbox_needs_root_and_the_setuid_bit() {
        assert!(sandbox_helper_ready(0, 0o104755));
        assert!(!sandbox_helper_ready(0, 0o100755));
        assert!(!sandbox_helper_ready(1000, 0o104755));
    }
}
