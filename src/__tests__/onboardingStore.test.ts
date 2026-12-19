import { beforeEach, describe, expect, test } from "bun:test";

const memory = new Map<string, string>();
const fakeStorage = {
  getItem: (k: string) => memory.get(k) ?? null,
  setItem: (k: string, v: string) => void memory.set(k, v),
  removeItem: (k: string) => void memory.delete(k),
  clear: () => memory.clear(),
};
Object.assign(globalThis, { localStorage: fakeStorage });
Object.assign(globalThis, { window: globalThis });

const { STEP_ORDER, useOnboardingStore, clearOnboardingProgress } =
  await import("@/components/onboarding/onboardingStore");

const KEY = "ghostwriter.onboarding";
const state = () => useOnboardingStore.getState();
const saved = () => JSON.parse(memory.get(KEY) ?? "null");

beforeEach(() => {
  memory.clear();
  state().reset(true);
  state().reset(false);
});

describe("step order", () => {
  test("runs welcome to done in the documented order", () => {
    expect(STEP_ORDER).toEqual([
      "welcome",
      "permissions",
      "model",
      "demo",
      "try",
      "done",
    ]);
  });

  test("a fresh flow starts on the first step with English suggested", () => {
    expect(state().step).toBe(STEP_ORDER[0]);
    expect(state().languages).toContain("en-US");
    expect(state().lessons).toEqual({ hold: false, tap: false });
    expect(state().returnTo).toBeNull();
    expect(state().atLogin).toBe(true);
  });

  test("walking every step in order saves each one", () => {
    for (const step of STEP_ORDER) {
      state().set({ step });
      expect(state().step).toBe(step);
      expect(saved().step).toBe(step);
    }
  });
});

describe("set and setLessons", () => {
  test("set patches state and persists it", () => {
    state().set({ modelId: "small", languages: ["fr", "en"] });
    expect(state().modelId).toBe("small");
    expect(saved()).toMatchObject({
      modelId: "small",
      languages: ["fr", "en"],
    });
  });

  test("setLessons merges one lesson without losing the other", () => {
    state().setLessons({ hold: true });
    state().setLessons({ tap: true });
    expect(state().lessons).toEqual({ hold: true, tap: true });
    expect(saved().lessons).toEqual({ hold: true, tap: true });
  });

  test("returnTo sends the flow back to a screen and then clears", () => {
    state().set({ step: "done" });
    state().set({ step: "model", returnTo: "done" });
    expect(state().returnTo).toBe("done");
    state().set({ step: state().returnTo ?? "demo", returnTo: null });
    expect(state().step).toBe("done");
    expect(saved().returnTo).toBeNull();
  });

  test("downloadFailed is session-only and never saved", () => {
    state().set({ downloadFailed: true, downloadId: "m" });
    expect(state().downloadFailed).toBe(true);
    expect(saved()).not.toHaveProperty("downloadFailed");
    expect(saved().downloadId).toBe("m");
  });
});

describe("preview mode", () => {
  test("a preview never writes progress", () => {
    state().reset(true);
    state().set({ step: "try" });
    expect(state().preview).toBe(true);
    expect(state().step).toBe("try");
    expect(memory.has(KEY)).toBe(false);
  });

  test("reset(true) starts fresh even when progress was saved", () => {
    state().set({ step: "demo" });
    state().reset(true);
    expect(state().step).toBe("welcome");
    expect(state().preview).toBe(true);
  });

  test("reset(false) restores the saved progress", () => {
    state().set({ step: "demo", modelId: "turbo" });
    state().reset(true);
    state().reset(false);
    expect(state().step).toBe("demo");
    expect(state().modelId).toBe("turbo");
    expect(state().preview).toBe(false);
  });
});

describe("loading saved progress", () => {
  test("malformed JSON starts fresh", () => {
    memory.set(KEY, "{not json");
    state().reset(false);
    expect(state().step).toBe("welcome");
  });

  test("a bad field falls back by itself and good fields survive", () => {
    memory.set(
      KEY,
      JSON.stringify({ step: "nonsense", modelId: "base", atLogin: "yes" }),
    );
    state().reset(false);
    expect(state().step).toBe("welcome");
    expect(state().modelId).toBe("base");
    expect(state().atLogin).toBe(true);
  });

  test("a saved step is restored", () => {
    memory.set(KEY, JSON.stringify({ step: "model", returnTo: "done" }));
    state().reset(false);
    expect(state().step).toBe("model");
    expect(state().returnTo).toBe("done");
  });
});

describe("completion", () => {
  test("clearOnboardingProgress forgets saved progress and resets memory", () => {
    state().set({ step: "try", modelId: "turbo" });
    clearOnboardingProgress();
    expect(memory.has(KEY)).toBe(false);
    expect(state().step).toBe("welcome");
    expect(state().modelId).toBeNull();
    expect(state().preview).toBe(false);
  });
});
