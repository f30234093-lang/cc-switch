import type { ReactNode } from "react";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { http, HttpResponse } from "msw";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { TFunction } from "i18next";
import type { Provider } from "@/types";
import type { AppMode } from "@/types/proxy";
import {
  buildSwitchSections,
  type ProviderSection,
} from "@/components/providers/presentation";
import {
  useAgyDesktop,
  withAgyDesktopButton,
} from "@/components/providers/useAgyDesktop";
import { server } from "../msw/server";
import { createTestQueryClient } from "../utils/testQueryClient";

const { toastSuccess, toastError } = vi.hoisted(() => ({
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
}));
vi.mock("@/lib/toast", () => ({
  toast: { success: toastSuccess, error: toastError },
}));

const TAURI_ENDPOINT = "http://tauri.local";

const official: Provider = {
  id: "agy-official",
  name: "Work account",
  settingsConfig: {},
  category: "official",
};

const relay: Provider = {
  id: "aistudio2api",
  name: "AIStudio2API",
  settingsConfig: {
    env: {
      GEMINI_API_KEY: "fixture",
      GOOGLE_GEMINI_BASE_URL: "http://127.0.0.1:2048",
    },
  },
};

function renderDesktop(enabled: boolean, launchable: boolean) {
  server.use(
    http.post(`${TAURI_ENDPOINT}/agy_desktop_launchable`, () =>
      HttpResponse.json(launchable),
    ),
  );
  const client = createTestQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  return { client, ...renderHook(() => useAgyDesktop(enabled), { wrapper }) };
}

describe("useAgyDesktop", () => {
  beforeEach(() => {
    toastSuccess.mockReset();
    toastError.mockReset();
  });

  it("offers no action until a launchable desktop app is found", async () => {
    const calls = vi.fn();
    server.use(
      http.post(`${TAURI_ENDPOINT}/agy_desktop_launchable`, () => {
        calls();
        return HttpResponse.json(false);
      }),
    );
    const client = createTestQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useAgyDesktop(true), { wrapper });
    await waitFor(() => expect(calls).toHaveBeenCalled());
    expect(result.current.open).toBeUndefined();
    client.clear();
  });

  it("does not look for the app outside Antigravity", async () => {
    const { result, client } = renderDesktop(false, true);
    await act(async () => {});
    expect(result.current.open).toBeUndefined();
    expect(
      client.getQueryState(["agy-desktop", "launchable"])?.dataUpdatedAt,
    ).toBe(0);
    client.clear();
  });

  it("switches to the card, then refreshes the list, sign-in and tray like a switch does", async () => {
    const opened = vi.fn();
    const tray = vi.fn();
    server.use(
      http.post(
        `${TAURI_ENDPOINT}/open_agy_desktop_for_provider`,
        async ({ request }) => {
          opened(await request.json());
          return HttpResponse.json("switched");
        },
      ),
      http.post(`${TAURI_ENDPOINT}/update_tray_menu`, () => {
        tray();
        return HttpResponse.json(true);
      }),
    );
    const { result, client } = renderDesktop(true, true);
    await waitFor(() => expect(result.current.open).toBeDefined());
    const providersKey = ["providers", "agy"];
    const statusKey = ["managed-auth-status", "agy_oauth"];
    client.setQueryData(providersKey, { providers: {}, currentProviderId: "" });
    client.setQueryData(statusKey, { accounts: [] });

    await act(async () => {
      await result.current.open?.(relay);
    });

    expect(opened).toHaveBeenCalledWith({ providerId: "aistudio2api" });
    expect(toastSuccess).toHaveBeenCalledTimes(1);
    expect(toastSuccess.mock.calls[0][0]).toBe("provider.agyDesktop.switched");
    expect(toastError).not.toHaveBeenCalled();
    expect(client.getQueryState(providersKey)?.isInvalidated).toBe(true);
    expect(client.getQueryState(statusKey)?.isInvalidated).toBe(true);
    expect(tray).toHaveBeenCalledTimes(1);
    client.clear();
  });

  it("stays quiet and leaves the tray alone when the card was already in use", async () => {
    const tray = vi.fn();
    server.use(
      http.post(`${TAURI_ENDPOINT}/open_agy_desktop_for_provider`, () =>
        HttpResponse.json("opened"),
      ),
      http.post(`${TAURI_ENDPOINT}/update_tray_menu`, () => {
        tray();
        return HttpResponse.json(true);
      }),
    );
    const { result, client } = renderDesktop(true, true);
    await waitFor(() => expect(result.current.open).toBeDefined());
    await act(async () => {
      await result.current.open?.(official);
    });
    expect(toastSuccess).not.toHaveBeenCalled();
    expect(toastError).not.toHaveBeenCalled();
    expect(tray).not.toHaveBeenCalled();
    client.clear();
  });

  it("shows the backend reason, such as quitting the running app first", async () => {
    server.use(
      http.post(`${TAURI_ENDPOINT}/open_agy_desktop_for_provider`, () =>
        HttpResponse.text("quit it first", { status: 500 }),
      ),
    );
    const { result, client } = renderDesktop(true, true);
    await waitFor(() => expect(result.current.open).toBeDefined());
    await act(async () => {
      await result.current.open?.(official);
    });
    expect(toastError).toHaveBeenCalledTimes(1);
    expect(toastError.mock.calls[0][1]).toMatchObject({
      description: "quit it first",
    });
    client.clear();
  });
});

describe("withAgyDesktopButton", () => {
  const t = ((key: string) => key) as unknown as TFunction;
  const needsRoute: Provider = {
    id: "needs-route",
    name: "needs-route",
    settingsConfig: {},
  };

  function sections(active: AppMode, view: AppMode, routing = false) {
    return buildSwitchSections({
      app: "agy",
      t,
      providers: [official, relay, needsRoute],
      active,
      view,
      directId: "aistudio2api",
      routeId: active === "direct" ? null : "agy-official",
      failoverOn: false,
      queue: [],
      stackMembers: new Map(),
      routingReason: () => "reason",
      serviceRunning: false,
      actions: {
        switchDirect: vi.fn(),
        needsRouteDialog: vi.fn(),
        exitAndUse: vi.fn(),
        routeTo: vi.fn(),
        queueAdd: vi.fn(),
        queueRemove: vi.fn(),
        queueMove: vi.fn(),
        stackAdd: vi.fn(),
        stackRemove: vi.fn(),
        stackSetDefault: vi.fn(),
      },
    }).map((section) =>
      routing
        ? {
            ...section,
            items: section.items.map((item) =>
              item.provider.id === "needs-route"
                ? {
                    ...item,
                    presentation: {
                      ...item.presentation,
                      chips: [
                        ...item.presentation.chips,
                        {
                          key: "needsRoute",
                          label: "",
                          tone: "outline" as const,
                        },
                      ],
                    },
                  }
                : item,
            ),
          }
        : section,
    );
  }

  const keys = (list: ProviderSection[], id: string) =>
    list
      .flatMap((section) => section.items)
      .find((item) => item.provider.id === id)
      ?.presentation.buttons.map((button) => button.key);

  it("adds the button to the card in use and to cards that switch directly", () => {
    const open = vi.fn();
    const result = withAgyDesktopButton(sections("direct", "direct"), t, open);
    // 使用中的卡：只有状态，加上「打开桌面版」
    expect(keys(result, "aistudio2api")).toEqual(["openDesktop"]);
    // 其他卡：「启用」后面跟着「打开桌面版」
    expect(keys(result, "agy-official")).toEqual(["switch", "openDesktop"]);
    const button = result
      .flatMap((section) => section.items)
      .find((item) => item.provider.id === "agy-official")
      ?.presentation.buttons.find((entry) => entry.key === "openDesktop");
    expect(button?.label).toBe("provider.openAgyDesktop");
    button?.onClick();
    expect(open).toHaveBeenCalledWith(official);
  });

  it("leaves out cards that need the routing prompt first", () => {
    const result = withAgyDesktopButton(
      sections("direct", "direct", true),
      t,
      vi.fn(),
    );
    expect(keys(result, "needs-route")).toEqual(["switch"]);
  });

  it("does not touch cards whose action goes back to direct while routing", () => {
    const result = withAgyDesktopButton(
      sections("route", "direct"),
      t,
      vi.fn(),
    );
    for (const id of ["agy-official", "aistudio2api", "needs-route"]) {
      expect(keys(result, id)).not.toContain("openDesktop");
    }
  });
});
