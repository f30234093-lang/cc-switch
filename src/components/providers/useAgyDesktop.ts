import { useCallback, useMemo, useRef } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { toast } from "@/lib/toast";
import { providersApi } from "@/lib/api";
import {
  agyDesktopLaunchable,
  openAgyDesktopForProvider,
} from "@/lib/api/agyDesktop";
import { invalidateAgyLoginCaches } from "@/lib/query/subscription";
import { extractErrorMessage } from "@/utils/errorUtils";
import type { AppId } from "@/lib/api";
import type { Provider } from "@/types";
import type { ProviderSection } from "./presentation";

/**
 * Antigravity 卡片上的「打开桌面端」（CC Switch 定制功能，上游没有）。
 *
 * 上游的 Antigravity 是切换式的：启用哪张卡，就把它写进 CLI 和桌面端共用的 config.json，
 * 桌面端只在启动时读。所以在一张卡上点「打开桌面端」，就是这张卡不在用时先启用它（官方卡
 * 绑了号还会换登录），再打开桌面端；已经在用就只是打开或切到前台。桌面端开着又要换卡或换号
 * 时后端会拒绝，提示先退出它。只有找到了能直接启动的桌面端（后端 `desktop::app_path`）才有
 * 这个按钮。
 */

export const AGY_DESKTOP_LAUNCHABLE_KEY = [
  "agy-desktop",
  "launchable",
] as const;

export function useAgyDesktop(enabled: boolean) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: launchable } = useQuery({
    queryKey: AGY_DESKTOP_LAUNCHABLE_KEY,
    queryFn: agyDesktopLaunchable,
    enabled,
    staleTime: 60_000,
  });
  // 连点时只开一次
  const busy = useRef(false);

  const open = useCallback(
    async (provider: Provider) => {
      if (busy.current) return;
      busy.current = true;
      let switched = false;
      try {
        const result = await openAgyDesktopForProvider(provider.id);
        switched = result === "switched";
        if (switched) {
          toast.success(
            t("provider.agyDesktop.switched", { name: provider.name }),
            { closeButton: true },
          );
        }
      } catch (error) {
        toast.error(t("provider.agyDesktop.openFailed"), {
          description: extractErrorMessage(error) || String(error),
          closeButton: true,
        });
      } finally {
        busy.current = false;
        // 和上游切换供应商之后一样刷新列表、登录和托盘；失败前也可能已经切过去了
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: ["providers", "agy"] }),
          invalidateAgyLoginCaches(queryClient),
          queryClient.invalidateQueries({
            queryKey: AGY_DESKTOP_LAUNCHABLE_KEY,
          }),
        ]);
        if (switched) {
          await providersApi.updateTrayMenu().catch((error) => {
            console.error(
              "Failed to update tray menu after opening Antigravity",
              error,
            );
          });
        }
      }
    },
    [queryClient, t],
  );

  return { open: enabled && launchable ? open : undefined };
}

/**
 * 在上游排好的卡片上加「打开桌面端」按钮。只加在能直接用的卡上：正在用的那张，以及主按钮就是
 * 「启用」的卡。需要路由的卡（启用前要先看路由提示）、整卡变淡不能用的卡、路由页上的卡都不加，
 * 免得绕开上游的确认和拦截。
 */
export function withAgyDesktopButton(
  sections: ProviderSection[],
  t: TFunction,
  open: (provider: Provider) => void,
): ProviderSection[] {
  return sections.map((section) => ({
    ...section,
    items: section.items.map((item) => {
      const { presentation, provider } = item;
      const inUse = Boolean(presentation.status);
      const switchable = presentation.buttons.some(
        (button) => button.key === "switch",
      );
      const needsRoute = presentation.chips.some(
        (chip) => chip.key === "needsRoute",
      );
      if (presentation.dim || needsRoute || (!inUse && !switchable)) {
        return item;
      }
      return {
        ...item,
        presentation: {
          ...presentation,
          buttons: [
            ...presentation.buttons,
            {
              key: "openDesktop",
              label: t("provider.openAgyDesktop"),
              onClick: () => open(provider),
            },
          ],
        },
      };
    }),
  }));
}

/** ProviderList 用：Antigravity 的卡片加上「打开桌面端」，其他应用原样返回。 */
export function useAgyDesktopSections(
  appId: AppId,
  sections: ProviderSection[],
): ProviderSection[] {
  const { t } = useTranslation();
  const { open } = useAgyDesktop(appId === "agy");
  return useMemo(
    () => (open ? withAgyDesktopButton(sections, t, open) : sections),
    [sections, t, open],
  );
}
