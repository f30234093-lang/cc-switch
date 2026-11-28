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
//! 第三方 Key 卡也能打开桌面版：用语言服务自带的「LLM 网关」环境变量启动，不经 Google 登录，
//! 模型和对话都走卡上的地址（见 [`gateway_env`]）。
//!
//! 安装位置（2.36 的官方安装包，Windows / Linux 按安装包和 electron-builder 的默认值推断，未实测）：
//! - macOS：`/Applications` 或 `~/Applications` 下的 `Antigravity.app`。
//! - Windows：NSIS 安装包，按用户装在 `%LOCALAPPDATA%\Programs\Antigravity`，按机器装在
//!   `%ProgramFiles%\Antigravity`，主程序 `Antigravity.exe`。
//! - Linux：`.deb` 装在 `/opt/Antigravity`，主程序 `antigravity`；AppImage 只有一个文件，在
//!   `~/Applications`、`~/.local/bin`、`~/Downloads` 里按文件名找。Flatpak 版 CC Switch 看不到
//!   `/opt`，也启动不了沙盒外的程序，不支持。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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

// ---------- 用第三方 Key 打开：LLM 网关 ----------
//
// 桌面版的语言服务支持企业用的「LLM 网关」，全靠环境变量配置（它把这些变量当作管理员设置
// 读）。设了 `AGY_LLM_GATEWAY_URL` 就不再要 Google 登录：模型列表取自网关的
// `GET /v1beta/models`，对话发到 `POST /v1beta/models/<模型>:streamGenerateContent?alt=sse`，
// 和 Gemini API 一样。`AGY_LLM_GATEWAY_API_KEY` 以 `Authorization: Bearer` 发出，
// `AGY_LLM_GATEWAY_HEADERS` 是 JSON 对象，原样加到每个请求上。协议只认 `genai` 和 `openai`。
// 以上都是 2.35.2 实测（本地假 Gemini 服务 + AIStudio2API）。
//
// 桌面版只能开一个，模式在启动时定下：开着时再启动只会唤起已开的窗口，带的环境变量不生效。

/// 网关相关的全部变量。启动前先清掉，免得 CC Switch 进程环境里残留的值混进来。
const GATEWAY_VARS: &[&str] = &[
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

/// 卡上没填地址时用的 Gemini 官方 API。
pub const GEMINI_API_URL: &str = "https://generativelanguage.googleapis.com";

/// 用一张 Key 卡打开桌面版要给的环境变量。地址和 agy 的 `GOOGLE_GEMINI_BASE_URL` 同义（都会
/// 接上 `/v1beta/...`）。Key 总是放进 `x-goog-api-key`；第三方地址再以 Bearer 发一份，中转站
/// 两种认法都有。Google 自己的地址只给 `x-goog-api-key`：它会把 Bearer 当成 OAuth 令牌。
/// 不设模型：模型列表由网关提供（只给一份固定列表时，桌面版还要的内部模型找不到，对话会失败）。
pub fn gateway_env(api_key: &str, base_url: Option<&str>) -> Vec<(&'static str, String)> {
    let url = base_url
        .map(|url| url.trim().trim_end_matches('/'))
        .filter(|url| !url.is_empty())
        .unwrap_or(GEMINI_API_URL)
        .to_string();
    let headers = serde_json::json!({ "x-goog-api-key": api_key }).to_string();
    let mut env = vec![
        ("AGY_LLM_GATEWAY_WIRE_PROTOCOL", "genai".to_string()),
        ("AGY_LLM_GATEWAY_HEADERS", headers),
    ];
    if !is_google_endpoint(&url) {
        env.push(("AGY_LLM_GATEWAY_API_KEY", api_key.to_string()));
    }
    env.insert(0, ("AGY_LLM_GATEWAY_URL", url));
    env
}

fn is_google_endpoint(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':', '?'])
        .next()
        .is_some_and(|host| host.eq_ignore_ascii_case("generativelanguage.googleapis.com"))
}

/// CC Switch 用 Key 启动的那个桌面版：哪张卡、进程退出了没有。
struct GatewayLaunch {
    provider_id: String,
    exited: Arc<AtomicBool>,
}

static GATEWAY_LAUNCH: Mutex<Option<GatewayLaunch>> = Mutex::new(None);

/// CC Switch 用 Key 启动、现在还开着的桌面版属于哪张卡。用户自己从桌面、开始菜单打开的不算
/// （那是官方登录）；CC Switch 重启后也不知道。
pub fn gateway_provider() -> Option<String> {
    let guard = GATEWAY_LAUNCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .filter(|launch| !launch.exited.load(Ordering::SeqCst))
        .map(|launch| launch.provider_id.clone())
}

/// 用官方登录打开桌面版；已经开着时只是切到前台（再启动会唤起已开的窗口）。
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
        spawn(app, &[]).map(|_| ())
    }
}

/// 用这张 Key 卡的网关变量启动桌面版，并记下是哪张卡。调用前要确认桌面版没在跑。
pub fn launch_gateway(
    app: &Path,
    provider_id: &str,
    env: &[(&'static str, String)],
) -> Result<(), AppError> {
    let exited = spawn(&executable(app), env)?;
    *GATEWAY_LAUNCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(GatewayLaunch {
        provider_id: provider_id.to_string(),
        exited,
    });
    Ok(())
}

/// 直接运行的主程序：macOS 要绕过 `open`（`open` 不把环境变量交给程序），其他平台就是它本身。
fn executable(app: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        app.join("Contents").join("MacOS").join("Antigravity")
    }
    #[cfg(not(target_os = "macos"))]
    {
        app.to_path_buf()
    }
}

/// 不经 CC Switch 的终端，直接起桌面版的主程序，只给它 `env` 这些变量（先清掉 Key 和网关变量，
/// 和「添加账号」打开的 agy 一样，免得 CC Switch 环境里残留的值改了登录方式）。返回的标记在
/// 进程退出后变成 `true`。
fn spawn(exe: &Path, env: &[(&'static str, String)]) -> Result<Arc<AtomicBool>, AppError> {
    let mut command = Command::new(exe);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for var in ["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"]
        .iter()
        .chain(GATEWAY_VARS)
    {
        command.env_remove(var);
    }
    command.envs(env.iter().map(|(key, value)| (*key, value)));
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
    let exited = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&exited);
    // 收掉退出的子进程（免得留下僵尸进程），顺便记下它退出了
    std::thread::spawn(move || {
        let _ = child.wait();
        flag.store(true, Ordering::SeqCst);
    });
    Ok(exited)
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

/// 「请先退出它」：macOS 带上 ⌘Q。
fn quit_hint() -> (&'static str, &'static str) {
    if cfg!(target_os = "macos") {
        (
            "请先退出它（⌘Q），再打开",
            "quit it first (⌘Q), then open it again",
        )
    } else {
        (
            "请先完全退出它，再打开",
            "quit it completely first, then open it again",
        )
    }
}

/// Key 卡要打开桌面版，但桌面版已经开着（官方登录、别的卡，或 CC Switch 不知道是怎么开的）。
pub fn quit_to_use_key_error(provider_name: &str) -> AppError {
    let (zh_hint, en_hint) = quit_hint();
    AppError::localized(
        "agy.desktop.quit_to_use_key",
        format!(
            "Antigravity 桌面版正在运行：它只能开一个，开着时不会改用「{provider_name}」的 Key 和地址。{zh_hint}。"
        ),
        format!(
            "The Antigravity desktop app is already running, and a running instance won't switch to the key and endpoint of \"{provider_name}\". Only one instance can run, so {en_hint}."
        ),
    )
}

/// 官方卡要打开桌面版，但桌面版正用某张 Key 卡的地址开着。
pub fn quit_to_use_login_error() -> AppError {
    let (zh_hint, en_hint) = quit_hint();
    AppError::localized(
        "agy.desktop.quit_to_use_login",
        format!("Antigravity 桌面版正用另一张卡的 Key 和地址运行，要改用官方登录，{zh_hint}。"),
        format!(
            "The Antigravity desktop app is running with another card's key and endpoint. To use the official sign-in, {en_hint}."
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_map(env: &[(&'static str, String)]) -> std::collections::HashMap<&'static str, String> {
        env.iter().cloned().collect()
    }

    #[test]
    fn gateway_env_for_a_relay_sends_the_key_both_ways() {
        let env = env_map(&gateway_env("sk-test", Some(" http://127.0.0.1:2048/ ")));
        assert_eq!(env["AGY_LLM_GATEWAY_URL"], "http://127.0.0.1:2048");
        assert_eq!(env["AGY_LLM_GATEWAY_WIRE_PROTOCOL"], "genai");
        assert_eq!(env["AGY_LLM_GATEWAY_API_KEY"], "sk-test");
        let headers: serde_json::Value =
            serde_json::from_str(&env["AGY_LLM_GATEWAY_HEADERS"]).unwrap();
        assert_eq!(headers, serde_json::json!({ "x-goog-api-key": "sk-test" }));
        assert!(!env.contains_key("AGY_LLM_GATEWAY_MODELS"));
    }

    #[test]
    fn gateway_env_for_google_uses_only_the_api_key_header() {
        for base in [
            None,
            Some(""),
            Some("https://generativelanguage.googleapis.com"),
            Some("https://GenerativeLanguage.googleapis.com:443/"),
        ] {
            let env = env_map(&gateway_env("AIza-test", base));
            assert!(
                env["AGY_LLM_GATEWAY_URL"].starts_with("https://"),
                "{base:?}"
            );
            assert!(!env.contains_key("AGY_LLM_GATEWAY_API_KEY"), "{base:?}");
            assert!(env["AGY_LLM_GATEWAY_HEADERS"].contains("AIza-test"));
        }
        assert_eq!(
            env_map(&gateway_env("k", None))["AGY_LLM_GATEWAY_URL"],
            GEMINI_API_URL
        );
        // 主机名只是长得像也不算
        assert!(!is_google_endpoint(
            "https://generativelanguage.googleapis.com.example.org"
        ));
    }

    #[test]
    fn gateway_launch_is_remembered_until_the_process_exits() {
        let exited = Arc::new(AtomicBool::new(false));
        *GATEWAY_LAUNCH.lock().unwrap() = Some(GatewayLaunch {
            provider_id: "relay".into(),
            exited: Arc::clone(&exited),
        });
        assert_eq!(gateway_provider().as_deref(), Some("relay"));
        exited.store(true, Ordering::SeqCst);
        assert_eq!(gateway_provider(), None);
        *GATEWAY_LAUNCH.lock().unwrap() = None;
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
