import { invoke } from "@tauri-apps/api/core";

/**
 * 从 Antigravity 卡片打开桌面端（CC Switch 定制功能，上游没有）。单独一个文件，同步上游时少冲突。
 */

/**
 * 「打开桌面端」实际做了什么：`opened` 这张卡本来就在用，直接打开（开着时切到前台）；
 * `switched` 先启用了这张卡（或换到它绑定的账号），再打开。
 */
export type AgyDesktopOpenResult = "opened" | "switched";

/** 这台电脑上找不找得到能直接启动的 Antigravity 桌面端（决定卡片上出不出按钮）。 */
export async function agyDesktopLaunchable(): Promise<boolean> {
  return invoke<boolean>("agy_desktop_launchable");
}

/**
 * 用这张卡打开桌面端。卡不在用时先按上游的切换启用它；桌面端开着又要换卡或换号时，后端
 * 会要求先退出它。
 */
export async function openAgyDesktopForProvider(
  providerId: string,
): Promise<AgyDesktopOpenResult> {
  return invoke<AgyDesktopOpenResult>("open_agy_desktop_for_provider", {
    providerId,
  });
}
