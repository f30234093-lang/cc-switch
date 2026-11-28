import type { ReactNode } from "react";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { http, HttpResponse } from "msw";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Provider } from "@/types";
import { useAgyDesktop } from "@/components/providers/useAgyDesktop";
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

function renderDesktop(enabled: boolean, installed: boolean) {
  server.use(
    http.post(`${TAURI_ENDPOINT}/agy_desktop_status`, () =>
      HttpResponse.json({ installed, running: false }),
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

  it("offers no action until the desktop app is installed", async () => {
    const statusCalls = vi.fn();
    server.use(
      http.post(`${TAURI_ENDPOINT}/agy_desktop_status`, () => {
        statusCalls();
        return HttpResponse.json({ installed: false, running: false });
      }),
    );
    const client = createTestQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useAgyDesktop(true), { wrapper });
    await waitFor(() => expect(statusCalls).toHaveBeenCalled());
    expect(result.current.open).toBeUndefined();
    client.clear();
  });

  it("does not ask for the status outside Antigravity", async () => {
    const { result, client } = renderDesktop(false, true);
    await act(async () => {});
    expect(result.current.open).toBeUndefined();
    expect(client.getQueryState(["agy-desktop", "status"])?.dataUpdatedAt).toBe(
      0,
    );
    client.clear();
  });

  it("opens the app for the card and says when it switched the account", async () => {
    const opened = vi.fn();
    server.use(
      http.post(`${TAURI_ENDPOINT}/open_agy_desktop`, async ({ request }) => {
        opened(await request.json());
        return HttpResponse.json("switched");
      }),
    );
    const { result, client } = renderDesktop(true, true);
    await waitFor(() => expect(result.current.open).toBeDefined());
    const statusKey = ["managed-auth-status", "agy_oauth"];
    client.setQueryData(statusKey, { accounts: [] });

    await act(async () => {
      await result.current.open?.(official);
    });

    expect(opened).toHaveBeenCalledWith({ providerId: "agy-official" });
    expect(toastSuccess).toHaveBeenCalledTimes(1);
    expect(toastSuccess.mock.calls[0][0]).toBe("provider.agyDesktop.switched");
    expect(toastError).not.toHaveBeenCalled();
    // 切了号：授权中心的 Antigravity 列表要重读
    expect(client.getQueryState(statusKey)?.isInvalidated).toBe(true);
    client.clear();
  });

  it("says when a key card started the app through its endpoint", async () => {
    server.use(
      http.post(`${TAURI_ENDPOINT}/open_agy_desktop`, () =>
        HttpResponse.json("gateway"),
      ),
    );
    const { result, client } = renderDesktop(true, true);
    await waitFor(() => expect(result.current.open).toBeDefined());
    await act(async () => {
      await result.current.open?.({ ...relay });
    });
    expect(toastSuccess).toHaveBeenCalledTimes(1);
    expect(toastSuccess.mock.calls[0][0]).toBe("provider.agyDesktop.gateway");
    client.clear();
  });

  it.each(["opened", "focused"])(
    "stays quiet when it only %s the app",
    async (outcome) => {
      server.use(
        http.post(`${TAURI_ENDPOINT}/open_agy_desktop`, () =>
          HttpResponse.json(outcome),
        ),
      );
      const { result, client } = renderDesktop(true, true);
      await waitFor(() => expect(result.current.open).toBeDefined());
      await act(async () => {
        await result.current.open?.(official);
      });
      expect(toastSuccess).not.toHaveBeenCalled();
      expect(toastError).not.toHaveBeenCalled();
      client.clear();
    },
  );

  it("shows the backend reason, such as quitting the running app first", async () => {
    server.use(
      http.post(`${TAURI_ENDPOINT}/open_agy_desktop`, () =>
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
