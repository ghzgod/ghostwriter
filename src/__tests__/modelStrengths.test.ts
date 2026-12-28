import { describe, expect, test } from "bun:test";
import type { TFunction } from "i18next";
import en from "@/i18n/locales/en/translation.json";
import {
  aboutModel,
  errorText,
  factsHint,
  modelFacts,
} from "@/components/shared/modelTable/describe";
import { picksFor } from "@/lib/models/catalog";
import { LANGUAGES } from "@/lib/constants/languages";
import {
  catalog,
  modelMatchesLanguage,
  type CatalogModel,
} from "@/lib/models/core";
import { makeGrading } from "@/lib/models/grading";
import { strengthsOf } from "@/lib/models/strengths";

/** The English strings, filled in as i18next does. */
const t = ((key: string, values: Record<string, unknown> = {}) => {
  const text = key
    .split(".")
    .reduce<unknown>((at, k) => (at as Record<string, unknown>)?.[k], en);
  if (typeof text !== "string") throw new Error(`no text for ${key}`);
  return text.replace(/{{(\w+)}}/g, (_, k) => String(values[k]));
}) as unknown as TFunction;

const speech = catalog.models.filter((m) => m.role === "asr");
const byId = (id: string): CatalogModel => {
  const model = catalog.getModel(id);
  if (!model) throw new Error(`${id} is not in the catalog`);
  return model;
};
const entry = (model: CatalogModel) => ({
  kind: "curated" as const,
  model,
  languages: [...model.languages],
  sizeMb: 640,
});
const grading = (langs: string[]) => makeGrading(langs, "accelerated", []);
const about = (id: string, langs = ["en"]) =>
  aboutModel(entry(byId(id)), grading(langs), t, "en");

describe("what a model is good for", () => {
  test("every speech model in the catalog says something", () => {
    for (const m of speech) {
      const text = aboutModel(entry(m), grading(["en"]), t, "en");
      expect(text.length, m.id).toBeGreaterThan(8);
      expect(text, m.id).not.toMatch(/{{|undefined|\.\.|\. *$/);
      expect(modelFacts(entry(m), grading(["en"]), t, "en"), m.id).toContain(
        "640 MB",
      );
    }
  });
  test("a recommended model says which languages it often gets wrong", () => {
    const line = (langs: string[]) => {
      const picks = picksFor(langs, () => true);
      const best = picks.find((p) => p.role === "pick");
      if (!best) throw new Error("no pick");
      const own = makeGrading(langs, "accelerated", picks);
      return aboutModel(entry(best.model), own, t, "en");
    };
    expect(line(["en", "ja", "ka"])).toBe("Often wrong in Georgian");
    expect(line(["am"])).toBe("Best so far, but often wrong");
    // One it can't hear at all is said first.
    expect(line(["ga", "fr"])).toBe("Can't transcribe Irish");
    expect(line(["en", "ka", "hy", "ta", "ml", "km", "my", "lo"])).toBe(
      "Best so far, but often wrong",
    );
  });
  test("the languages asked for come first, then the best measured", () => {
    const model = byId("parakeet-tdt-0.6b-v3");
    expect(strengthsOf(model, ["en-US"]).goodFor).toEqual(["en", "it"]);
    expect(strengthsOf(model, []).goodFor[0]).toBe("it");
  });
  test("a language heard badly is never called good", () => {
    for (const m of speech)
      for (const l of strengthsOf(m, ["en", "de", "hi"]).goodFor)
        expect(
          catalog.data.results[m.id].accuracy[l].error,
          `${m.id} ${l}`,
        ).toBeLessThan(10);
  });
  test("a model of one language names it", () => {
    expect(about("parakeet-tdt-0.6b-v2")).toBe(
      "English only. Fast without a GPU",
    );
    expect(about("gigaam-v3-e2e-ctc")).toStartWith("Russian only");
  });
  test("a line that starts with a language starts with a capital", () => {
    // French writes "anglais" in lower case.
    expect(
      aboutModel(entry(byId("parakeet-tdt-0.6b-v2")), grading(["en"]), t, "fr"),
    ).toStartWith("Anglais only");
  });
  test("a slow or non-commercial one says so", () => {
    expect(about("whisper-large-v3-turbo")).toEndWith("Slow without a GPU");
    expect(about("canary-1b")).toStartWith("Non-commercial only. Good");
  });
  test("a model made for one purpose says which", () => {
    expect(about("medasr")).toBe("For medical notes, weak on everyday speech");
  });
});

describe("the measurements line", () => {
  test("errors, wait, languages and size", () => {
    expect(
      modelFacts(entry(byId("parakeet-tdt-0.6b-v3")), grading(["en"]), t, "en"),
    ).toBe("4.8% errors · 1.2 s / 30 s · 25 languages · 640 MB");
  });
  test("no error rate for a language it doesn't hear", () => {
    expect(
      modelFacts(entry(byId("parakeet-tdt-0.6b-v2")), grading(["de"]), t, "en"),
    ).toBe("1.1 s / 30 s · 640 MB");
  });
  test("more errors than words spoken read as more than 100%", () => {
    expect(errorText(146.29, "en")).toBe(">100%");
    expect(errorText(100, "en")).toBe("100%");
    expect(errorText(4.13, "en")).toBe("4.1%");
  });
  test("the tooltip has every part of the line", () => {
    const hint = factsHint(
      entry(byId("parakeet-tdt-0.6b-v3")),
      grading(["en"]),
      t,
      "en",
    );
    expect(hint.split("\n")).toEqual([
      "4.8% errors in the test recordings",
      "About 1.2 s for 30 s of speech",
      "25 languages",
      "640 MB",
    ]);
  });
});

describe("the picks", () => {
  const picks = (langs: string[]) =>
    picksFor(langs, () => true).map(({ model, role }) => ({ model, role }));
  test("the faster model comes first when it is nearly as accurate", () => {
    for (const langs of [["en"], ["de"], ["es"], ["en", "de"]]) {
      const [first, second] = picks(langs);
      expect([first.role, second.role]).toEqual(["pick", "accurate"]);
      const g = grading(langs);
      expect(g.wait(first.model)!).toBeLessThan(g.wait(second.model)!);
      const added = g.error(first.model)! - g.error(second.model)!;
      expect(added).toBeGreaterThan(0);
      expect(added).toBeLessThanOrEqual(1.5);
    }
  });
  test("a clearly less accurate one stays second", () => {
    const [first, second] = picks(["pl"]);
    expect([first.role, second.role]).toEqual(["pick", "faster"]);
    const g = grading(["pl"]);
    expect(g.error(second.model)! - g.error(first.model)!).toBeGreaterThan(1.5);
  });
  test("a language with one pick keeps it", () => {
    expect(picks(["ru"]).map((p) => p.role)).toEqual(["pick"]);
  });
  test("where the curated models hear it badly, all are considered", () => {
    for (const langs of [["ky"], ["ka"], ["hy"], ["en", "ky"]])
      expect(picks(langs)[0].model.id).toBe("gigaam-multilingual-v2-e2e-rnnt");
  });

  // Every language, and every pair of the 40 that most models hear.
  const codes = LANGUAGES.map((l) => l.code);
  const top = codes.slice(0, 40);
  const sets = [
    ...codes.map((l) => [l]),
    ...top.flatMap((a, i) => top.slice(i + 1).map((b) => [a, b])),
    ...codes.map((l) => ["ky", l]).filter(([a, b]) => a !== b),
    ["fr", "ga"],
    ["ja", "ky", "ga"],
  ];
  test("every choice of languages has a recommended model", () => {
    for (const langs of sets) {
      const [first] = picks(langs);
      expect([langs, first?.role]).toEqual([langs, "pick"]);
      expect(langs.some((l) => modelMatchesLanguage(first.model, l))).toBe(
        true,
      );
    }
  });
  test("faster is faster, and more accurate makes fewer errors", () => {
    for (const tier of ["accelerated", "cpu"] as const)
      for (const langs of sets) {
        const found = picksFor(langs, () => true, tier);
        // Judged on the languages it hears, when none hears them all.
        const heard = langs.filter((l) =>
          modelMatchesLanguage(found[0].model, l),
        );
        const g = makeGrading(heard, tier, found);
        for (const { model, role } of found.slice(1)) {
          const [than, waits] = [g.error(found[0].model), g.wait(model)];
          const what = `${langs} ${tier} ${role} ${model.id}`;
          const slower = waits! > g.wait(found[0].model)!;
          expect(`${what} ${slower}`).toBe(`${what} ${role === "accurate"}`);
          if (role === "accurate") expect(g.error(model)!).toBeLessThan(than!);
        }
      }
  });
});
