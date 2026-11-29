//! Antigravity CLI 的卡片只用来打开终端，没有「启用」：官方卡按会话传 `--model`，第三方
//! Key 不进任何文件，只在 CC Switch 打开的终端里经环境变量传给 agy（见 `agy_config` 模块说明）。

use serde_json::{json, Value};

use crate::agy_config;
use crate::app_config::AppType;
use crate::database::Database;
use crate::error::AppError;
use crate::provider::Provider;
use crate::services::agy_account::{keychain, AgyAccountManager};
use crate::services::sync_protocol::sync_mutex;
use crate::store::AppState;

use super::{lock_native_provider_operations, ProviderService};

pub(crate) fn is_official(provider: &Provider) -> bool {
    // Provider names are user editable and must never silently select OAuth.
    provider.has_official_category()
        || provider
            .meta
            .as_ref()
            .and_then(|meta| meta.partner_promotion_key.as_deref())
            == Some("google-official")
}

fn bound_account_id(provider: &Provider) -> Option<String> {
    if !is_official(provider) {
        return None;
    }
    provider
        .meta
        .as_ref()?
        .managed_account_id_for("agy_oauth")
        .filter(|id| !id.trim().is_empty())
}

/// 保存官方卡的新账号绑定时，同步 agy 的全局登录。只改模型等字段时保留当前登录。
pub(crate) fn save_from_editor(
    state: &AppState,
    accounts: &AgyAccountManager,
    mut provider: Provider,
) -> Result<bool, AppError> {
    let app = AppType::Agy;
    let binding = bound_account_id(&provider);
    // Take the sync lock first, as restores may project provider configuration.
    // Snapshots must wait until the login switch has succeeded or the row is restored.
    let _sync_guard =
        (binding.is_some() && keychain::supported()).then(|| sync_mutex().blocking_lock());
    let _guard = lock_native_provider_operations(state, &app);
    ProviderService::prepare_new_provider(&app, &mut provider)?;
    let previous = state.db.get_provider_by_id(&provider.id, &app)?;
    let binding_changed = binding != previous.as_ref().and_then(bound_account_id);

    state.db.save_provider(&app, &provider)?;
    if !binding_changed {
        return Ok(true);
    }

    let written = tauri::async_runtime::block_on(switch_to_bound_account(accounts, &provider));
    ProviderService::keep_row_if_written(state, &app, &provider.id, previous.as_ref(), written)
}

/// 用授权中心的同一套切换逻辑，写入并核对 agy 的实际登录。
pub(crate) async fn switch_to_bound_account(
    accounts: &AgyAccountManager,
    provider: &Provider,
) -> Result<(), AppError> {
    let Some(account_id) = bound_account_id(provider).filter(|_| keychain::supported()) else {
        return Ok(());
    };
    if !accounts
        .list()
        .await
        .iter()
        .any(|account| account.id == account_id)
    {
        return Err(AppError::localized(
            "agy.account.bound_missing",
            format!(
                "「{}」绑定的 Antigravity 账号不在这台电脑的授权中心里：请先在授权中心添加它，或编辑这张卡改选账号",
                provider.name
            ),
            format!(
                "The Antigravity account bound to \"{}\" is not in this computer's Auth Center. Add it there, or edit the card to choose another account.",
                provider.name
            ),
        ));
    }
    accounts.switch_to(&account_id).await
}

/// 「打开桌面版」实际做了什么，界面据此提示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopOpen {
    /// 官方登录，没切号（开着时只是切到前台）
    Opened,
    /// 官方登录，先把共用的登录切到卡上绑定的账号
    Switched,
    /// 用这张卡的 Key 和地址启动
    Gateway,
    /// 这张卡的 Key 模式已经开着，只是切到前台
    Focused,
}

#[derive(Debug, PartialEq, Eq)]
enum DesktopPlan {
    Launch,
    Focus,
}

/// 要先让用户退出桌面版的几种情况。
#[derive(Debug, PartialEq, Eq)]
enum DesktopBlock {
    /// 官方卡要切号，桌面版开着（还用原来的号）
    AccountSwitch,
    /// Key 卡，桌面版已经用别的方式开着
    UseKey,
    /// 官方卡，桌面版正用某张 Key 卡开着
    UseLogin,
}

/// 桌面版只能开一个，用哪种方式（官方登录 / 哪张 Key 卡）在启动时定下，开着时再启动只会切到
/// 前台。`key_card` 是要用 Key 打开的卡；`gateway_running` 是 CC Switch 用 Key 启动、还开着的
/// 那张卡（见 `desktop::gateway_provider`）；`desktop_running` 是桌面版有没有在跑。
fn plan_desktop(
    key_card: Option<&str>,
    gateway_running: Option<&str>,
    desktop_running: bool,
    needs_switch: bool,
) -> Result<DesktopPlan, DesktopBlock> {
    match key_card {
        Some(card) if gateway_running == Some(card) => Ok(DesktopPlan::Focus),
        Some(_) if desktop_running || gateway_running.is_some() => Err(DesktopBlock::UseKey),
        Some(_) => Ok(DesktopPlan::Launch),
        None if gateway_running.is_some() => Err(DesktopBlock::UseLogin),
        None if needs_switch && desktop_running => Err(DesktopBlock::AccountSwitch),
        None => Ok(DesktopPlan::Launch),
    }
}

/// 用这张卡打开 Antigravity 桌面版。
///
/// - 带 Key 的卡：用桌面版自带的 LLM 网关变量启动（`desktop::gateway_env`），不要 Google 登录，
///   模型和对话都走卡上的地址；Key 只交给这一个桌面版进程，不写进任何文件。
/// - 官方登录卡：卡上绑了号就先把共用的登录切过去，再打开。需要切号而桌面版开着时不切也不打开
///   （开着的桌面版还用原来的号，续期时还会把原来的号写回去）。
///
/// 卡上的模型只对终端里的 agy 有效，桌面版的模型在它自己的界面里选。
pub(crate) async fn open_desktop(
    accounts: &AgyAccountManager,
    provider: &Provider,
) -> Result<DesktopOpen, AppError> {
    use crate::services::agy_account::desktop;

    if !desktop::supported() {
        return Err(desktop::unsupported_error());
    }
    let settings = live_settings(provider)?;
    let env_value = |key: &str| {
        settings
            .pointer(&format!("/env/{key}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let api_key = env_value("GEMINI_API_KEY");
    let base_url = env_value("GOOGLE_GEMINI_BASE_URL");

    let app = tauri::async_runtime::spawn_blocking(desktop::app_path)
        .await
        .map_err(|error| AppError::Message(error.to_string()))?
        .ok_or_else(desktop::not_installed_error)?;
    let desktop_running = tauri::async_runtime::spawn_blocking(desktop::running)
        .await
        .unwrap_or(true);
    let gateway_running = desktop::gateway_provider();
    let blocked = |block| match block {
        DesktopBlock::AccountSwitch => desktop::running_error(),
        DesktopBlock::UseKey => desktop::quit_to_use_key_error(&provider.name),
        DesktopBlock::UseLogin => desktop::quit_to_use_login_error(),
    };

    if let Some(api_key) = api_key {
        let plan = plan_desktop(
            Some(&provider.id),
            gateway_running.as_deref(),
            desktop_running,
            false,
        )
        .map_err(blocked)?;
        let provider_id = provider.id.clone();
        let opened = tauri::async_runtime::spawn_blocking(move || match plan {
            DesktopPlan::Focus => desktop::launch(&app).map(|_| DesktopOpen::Focused),
            DesktopPlan::Launch => {
                let env = desktop::gateway_env(&api_key, base_url.as_deref());
                desktop::launch_gateway(&app, &provider_id, &env).map(|_| DesktopOpen::Gateway)
            }
        })
        .await
        .map_err(|error| AppError::Message(error.to_string()))??;
        return Ok(opened);
    }

    let mut needs_switch = false;
    if let Some(account_id) = bound_account_id(provider).filter(|_| keychain::supported()) {
        // 绑的号不在这台电脑上时交给 switch_to_bound_account 报「账号不在授权中心」
        let known = accounts
            .list()
            .await
            .iter()
            .any(|account| account.id == account_id);
        let current = accounts.current_account_id().await;
        needs_switch = known && current.as_deref() != Some(account_id.as_str());
    }
    plan_desktop(
        None,
        gateway_running.as_deref(),
        desktop_running,
        needs_switch,
    )
    .map_err(blocked)?;
    switch_to_bound_account(accounts, provider).await?;
    tauri::async_runtime::spawn_blocking(move || desktop::launch(&app))
        .await
        .map_err(|error| AppError::Message(error.to_string()))??;
    Ok(if needs_switch {
        DesktopOpen::Switched
    } else {
        DesktopOpen::Opened
    })
}

fn live_settings(provider: &Provider) -> Result<Value, AppError> {
    crate::gemini_config::validate_gemini_settings(&provider.settings_config)?;
    let mut settings = provider.settings_config.clone();
    if is_official(provider) {
        if let Some(env) = settings.get_mut("env").and_then(Value::as_object_mut) {
            env.remove("GEMINI_API_KEY");
            env.remove("GOOGLE_GEMINI_BASE_URL");
        } else {
            settings
                .as_object_mut()
                .map(|obj| obj.insert("env".to_string(), json!({})));
        }
    }
    for value in [
        settings.pointer("/env/GEMINI_API_KEY"),
        settings.pointer("/env/GOOGLE_GEMINI_BASE_URL"),
        settings.pointer("/config/model/name"),
        settings.pointer("/env/GEMINI_MODEL"),
    ]
    .into_iter()
    .flatten()
    {
        if !value.is_null() && !value.is_string() {
            return Err(AppError::Config(
                "Antigravity credentials, endpoint and model must be strings".into(),
            ));
        }
        if value
            .as_str()
            .is_some_and(|text| text.chars().any(char::is_control))
        {
            return Err(AppError::Config(
                "Antigravity credentials, endpoint and model must be single-line values".into(),
            ));
        }
    }
    // A model-only environment still uses native login. Gemini CLI's generic
    // validator treats any nonempty env as API authentication, which rejects
    // GEMINI_MODEL written by the shared editor when no key is needed.
    let has_key = settings["env"]["GEMINI_API_KEY"]
        .as_str()
        .is_some_and(|value| !value.trim().is_empty());
    let has_endpoint = settings["env"]["GOOGLE_GEMINI_BASE_URL"]
        .as_str()
        .is_some_and(|value| !value.trim().is_empty());
    if has_endpoint && !has_key {
        return Err(AppError::localized(
            "gemini.validation.missing_api_key",
            "Gemini 配置缺少必需字段: GEMINI_API_KEY",
            "Gemini config missing required field: GEMINI_API_KEY",
        ));
    }
    Ok(settings)
}

/// 在终端里启动这张卡要用的参数；Key 卡会先建好它的私有目录。
pub(crate) fn terminal_launch(provider: &Provider) -> Result<agy_config::AgyLaunch, AppError> {
    let settings = live_settings(provider)?;
    agy_config::prepare_launch(&provider.id, &settings)
}

/// 会话页的恢复命令如果指向某张 Key 卡的私有目录，返回那张卡和会话 ID，好按「打开终端」
/// 的方式补上 Key 再恢复。认不出（官方登录会话、卡已删除）时返回 `None`，照原命令执行。
pub(crate) fn key_resume_target(
    db: &Database,
    command: &str,
) -> Result<Option<(Provider, String)>, AppError> {
    for provider in db
        .get_provider_rows(&AppType::Agy)?
        .into_readable("识别会话恢复命令")
        .into_values()
    {
        let dir = agy_config::key_profile_dir(&provider.id);
        let prefix = agy_config::resume_command(Some(&dir), "");
        let Some(id) = command.strip_prefix(&prefix) else {
            continue;
        };
        if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Ok(Some((provider, id.to_string())));
        }
    }
    Ok(None)
}

/// 启动时调用：撤掉 #8268 测试版装的包装脚本、`env` 文件和 shell PATH 片段，以及它写进
/// 真实 `settings.json` 的 `modelProvider`，让直接敲 `agy` 回到官方登录。模型不动。没有旧
/// 现场时什么都不做。
pub(crate) fn migrate_legacy_launcher(db: &Database) -> Result<(), AppError> {
    if agy_config::remove_legacy_launcher()? {
        agy_config::release_model_provider(db)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn provider(name: &str) -> Provider {
        Provider::with_id(
            "test".into(),
            name.into(),
            json!({"env":{"GEMINI_API_KEY":"fixture","GOOGLE_GEMINI_BASE_URL":"https://example.test"},"config":{"model":{"name":"test-model"}}}),
            None,
        )
    }
    #[test]
    fn agy_provider_names_do_not_override_credentials() {
        let row = provider("Google API key");
        assert!(!is_official(&row));
        assert_eq!(
            live_settings(&row).unwrap()["env"]["GEMINI_API_KEY"],
            "fixture"
        );
        let mut official = row;
        official.category = Some("official".into());
        let config = live_settings(&official).unwrap();
        assert!(config["env"].get("GEMINI_API_KEY").is_none());
        assert!(config["env"].get("GOOGLE_GEMINI_BASE_URL").is_none());
        assert_eq!(config["config"]["model"]["name"], "test-model");
    }
    #[test]
    fn agy_model_only_login_does_not_require_api_key() {
        let mut row = provider("Imported login");
        row.settings_config["env"] = json!({"GEMINI_MODEL":"gemini-3.8-flash-low"});
        assert!(live_settings(&row).is_ok());
    }

    #[test]
    fn agy_endpoint_requires_a_nonempty_key() {
        for key in [Value::Null, json!(""), json!("   ")] {
            let mut row = provider("Relay");
            row.settings_config["env"]["GEMINI_API_KEY"] = key;
            assert!(live_settings(&row).is_err());
        }
    }

    #[test]
    fn agy_key_can_use_the_default_google_endpoint() {
        let mut row = provider("Google API key");
        row.settings_config["env"] = json!({"GEMINI_API_KEY":"fixture"});
        assert!(live_settings(&row).is_ok());
    }

    #[test]
    fn agy_rejects_non_string_credentials_before_writing() {
        let mut row = provider("Relay");
        row.settings_config["env"]["GEMINI_API_KEY"] = json!(123);
        assert!(live_settings(&row).is_err());
    }

    #[test]
    fn desktop_key_cards_launch_only_when_the_desktop_is_closed() {
        // 关着：用 Key 启动
        assert_eq!(
            plan_desktop(Some("relay"), None, false, false),
            Ok(DesktopPlan::Launch)
        );
        // 这张卡已经开着：切到前台
        assert_eq!(
            plan_desktop(Some("relay"), Some("relay"), true, false),
            Ok(DesktopPlan::Focus)
        );
        // 官方登录开着、别的卡开着、或 CC Switch 不知道是怎么开的：先退出
        for (gateway, running) in [(None, true), (Some("other"), true), (Some("other"), false)] {
            assert_eq!(
                plan_desktop(Some("relay"), gateway, running, false),
                Err(DesktopBlock::UseKey),
                "{gateway:?} {running}"
            );
        }
    }

    #[test]
    fn desktop_login_cards_wait_for_key_mode_and_account_switches() {
        assert_eq!(
            plan_desktop(None, None, false, false),
            Ok(DesktopPlan::Launch)
        );
        // 开着、不用切号：打开就是切到前台
        assert_eq!(
            plan_desktop(None, None, true, false),
            Ok(DesktopPlan::Launch)
        );
        assert_eq!(
            plan_desktop(None, None, false, true),
            Ok(DesktopPlan::Launch)
        );
        assert_eq!(
            plan_desktop(None, None, true, true),
            Err(DesktopBlock::AccountSwitch)
        );
        assert_eq!(
            plan_desktop(None, Some("relay"), true, false),
            Err(DesktopBlock::UseLogin)
        );
    }

    #[test]
    fn agy_invalid_credentials_fail_before_writing() {
        let mut row = provider("Relay");
        row.settings_config["env"]["GEMINI_API_KEY"] = json!("bad\nkey");
        assert!(live_settings(&row).is_err());
    }
}
