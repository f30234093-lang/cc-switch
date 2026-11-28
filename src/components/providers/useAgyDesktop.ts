import { useCallback, useRef } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "@/lib/toast";
import { authApi } from "@/lib/api";
import { invalidateAgyLoginCaches } from "@/lib/query/subscription";
import { extractErrorMessage } from "@/utils/errorUtils";
import type { Provider } from "@/types";

export const AGY_DESKTOP_STATUS_KEY = ["agy-desktop", "status"] as const;

/**
 * Antigravity 官方卡的「打开桌面版」。桌面版（Antigravity.app）和 agy 共用钥匙串里的登录：
 * 卡上绑了号就先切过去再打开；需要切号而桌面版开着时后端会拒绝，提示用户先退出它。
 * 只有找到了桌面版（macOS / Windows / Linux，后端 `desktop::app_path`）才返回 `open`，
 * 卡片上才有这个按钮。
 */
export function useAgyDesktop(enabled: boolean) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const { data: status } = useQuery({
    queryKey: AGY_DESKTOP_STATUS_KEY,
    queryFn: authApi.agyDesktopStatus,
    enabled,
    staleTime: 60_000,
  });
  // 连点时只开一次
  const busy = useRef(false);

  const open = useCallback(
    async (provider: Provider) => {
      if (busy.current) return;
      busy.current = true;
      try {
        const switched = await authApi.openAgyDesktop(provider.id);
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
        // 可能切了号；失败前也可能已经把原来的登录收进授权中心
        await Promise.all([
          invalidateAgyLoginCaches(queryClient),
          queryClient.invalidateQueries({ queryKey: AGY_DESKTOP_STATUS_KEY }),
        ]);
      }
    },
    [queryClient, t],
  );

  return { open: enabled && status?.installed ? open : undefined };
}
