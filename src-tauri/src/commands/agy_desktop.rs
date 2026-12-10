//! 从 Antigravity 卡片打开桌面端（CC Switch 定制功能，上游没有），实现见
//! `services::agy_account::desktop`。单独放一个文件，同步上游时少冲突。

use tauri::Manager;

use crate::commands::agy_account::AgyAccountState;
use crate::services::agy_account::desktop::{self, DesktopOpen};
use crate::store::AppState;

/// 卡片上出不出「打开桌面端」：这台电脑上找得到能直接启动的桌面端。
#[tauri::command]
pub async fn agy_desktop_launchable() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| desktop::app_path().is_some())
        .await
        .map_err(|error| error.to_string())
}

/// 用这张卡打开 Antigravity 桌面端：卡不在用就先按上游的切换启用它，再打开。
#[tauri::command(rename_all = "camelCase")]
pub async fn open_agy_desktop_for_provider(
    app_handle: tauri::AppHandle,
    provider_id: String,
) -> Result<DesktopOpen, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_handle
            .try_state::<AppState>()
            .ok_or_else(|| "应用状态不可用".to_string())?;
        let accounts = app_handle
            .try_state::<AgyAccountState>()
            .ok_or_else(|| "应用状态不可用".to_string())?;
        desktop::open_for_provider(state.inner(), &accounts.0, &provider_id).map_err(String::from)
    })
    .await
    .map_err(|error| format!("打开桌面端的任务执行失败: {error}"))?
}
