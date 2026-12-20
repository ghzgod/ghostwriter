import { describe, expect, test } from "bun:test";
import {
  checkCopy,
  classify,
  titleCaseishWords,
  toTitleCase,
} from "../../scripts/copy-check";

const prose = new Set<string>(["tray.secureInputWarning"]);
const problems = (data: Record<string, unknown>) =>
  checkCopy(data, prose).map((f) => `${f.key}: ${f.problem}`);

describe("toTitleCase", () => {
  test("keeps short articles, conjunctions and prepositions lowercase", () => {
    expect(toTitleCase("keep the model loaded")).toBe("Keep the Model Loaded");
    expect(toTitleCase("hold to talk")).toBe("Hold to Talk");
    expect(toTitleCase("tap to start and stop")).toBe("Tap to Start and Stop");
    expect(toTitleCase("show in Finder")).toBe("Show in Finder");
  });

  test("capitalizes the first and last word and the word after a colon", () => {
    expect(toTitleCase("to")).toBe("To");
    expect(toTitleCase("move to")).toBe("Move To");
    expect(toTitleCase("ghost edit skipped: model at {{percent}}%")).toBe(
      "Ghost Edit Skipped: Model at {{percent}}%",
    );
  });

  test("capitalizes prepositions longer than three letters", () => {
    expect(toTitleCase("add from Hugging Face")).toBe("Add From Hugging Face");
    expect(toTitleCase("can't paste into admin apps")).toBe(
      "Can't Paste Into Admin Apps",
    );
  });

  test("leaves interpolation, units and fixed casing alone", () => {
    expect(toTitleCase("show {{count}} more")).toBe("Show {{count}} More");
    expect(toTitleCase("AirPods mode")).toBe("AirPods Mode");
    expect(toTitleCase("{{count}} s")).toBe("{{count}} s");
    expect(toTitleCase("Off (audio never saved)")).toBe(
      "Off (Audio Never Saved)",
    );
  });
});

describe("classify", () => {
  test("options, labels, titles and buttons are Title Case", () => {
    expect(classify("settings.advanced.x.options.a", prose)).toBe("title");
    expect(classify("settings.advanced.x.label", prose)).toBe("title");
    expect(classify("errors.pasteFailedTitle", prose)).toBe("title");
    expect(classify("settings.models.retry", prose)).toBe("title");
  });

  test("hints, descriptions and placeholders are sentence case", () => {
    expect(classify("settings.advanced.x.description", prose)).toBe("sentence");
    expect(classify("settings.dictionary.closeMatchHint", prose)).toBe(
      "sentence",
    );
    expect(classify("hfLink.placeholder", prose)).toBe("sentence");
    expect(classify("errors.pasteFailed", prose)).toBe("sentence");
  });

  test("the allowlist covers known prose and nothing else", () => {
    expect(classify("tray.secureInputWarning", prose)).toBe("prose");
    expect(classify("brand.newKey", prose)).toBeNull();
  });
});

describe("checkCopy", () => {
  test("flags a Title Case key written in sentence case, with the fix", () => {
    const fails = checkCopy(
      { settings: { a: { label: "Keep the mic open" } } },
      prose,
    );
    expect(fails).toHaveLength(1);
    expect(fails[0].key).toBe("settings.a.label");
    expect(fails[0].fix).toContain("Keep the Mic Open");
  });

  test("passes a correct Title Case key", () => {
    expect(
      problems({ settings: { a: { label: "Keep the Mic Open" } } }),
    ).toEqual([]);
  });

  test("flags a sentence case key that reads as Title Case", () => {
    const p = problems({
      settings: { a: { description: "Turns On The Whole Recording Pipeline" } },
    });
    expect(p).toHaveLength(1);
    expect(p[0]).toContain("sentence case expected");
  });

  test("lets sentence case keep proper nouns and fixed casing", () => {
    expect(titleCaseishWords("Sends text to Ghostwriter on macOS")).toEqual([]);
    expect(
      problems({
        settings: {
          a: { description: "Sends text to Ghost Edit in Hugging Face" },
        },
      }),
    ).toEqual([]);
  });

  test("flags a key that matches no class", () => {
    expect(problems({ brand: { newKey: "Something new" } })).toEqual([
      "brand.newKey: not classified as Title Case or sentence case",
    ]);
  });

  test("flags a group heading that repeats a row label in the same group", () => {
    const same = problems({
      settings: {
        dictionary: {
          askTitle: "Ask When Unsure",
          askToggle: "Ask when unsure",
        },
      },
    });
    expect(same.some((x) => x.includes("group heading repeats"))).toBe(true);
    expect(
      problems({
        settings: {
          dictionary: {
            askTitle: "Word Confirmation",
            askToggle: "Ask when unsure",
          },
        },
      }),
    ).toEqual([]);
  });

  test("a switch label that reads as a sentence must be sentence case", () => {
    const toggle = (text: string) =>
      problems({ settings: { dictionary: { askToggle: text } } });
    expect(toggle("Ask when unsure")).toEqual([]);
    expect(toggle("Ask When Unsure")).toEqual([
      "settings.dictionary.askToggle: switch label must be sentence case, When, Unsure capitalized",
    ]);
    expect(toggle("Show in Finder")).toEqual([]);
  });

  test("flags draft-sounding text", () => {
    const one = (text: string, key = "description") =>
      problems({ settings: { a: { [key]: text } } }).join();
    expect(one("Turns the the mic on")).toContain("doubled word");
    expect(one("TODO write this")).toContain("draft marker");
    expect(one("Turns it on ")).toContain("trailing space");
    expect(
      problems({ errors: { fooTitle: "Foo, e.g. Bar" } }).join(),
    ).toContain("e.g.");
  });

  test("a deliberate doubled word in an exempt key passes", () => {
    expect(
      problems({
        settings: { cleanup: { test: { sample: "um so the the meeting" } } },
      }).filter((x) => x.includes("doubled")),
    ).toEqual([]);
  });
});
