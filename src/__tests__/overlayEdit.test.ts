import { describe, expect, test } from "bun:test";
import {
  joinPreview,
  joinEdit,
  marksFor,
  marksLeft,
  newSpeech,
  settleNumber,
  withoutGuess,
  offsetInText,
} from "@/overlay/overlayEdit";
import editedNumbers from "../../src-tauri/fixtures/edited_numbers.json";

const tailAfter = (base: string, text: string) => newSpeech(base, text).tail;
const gapBefore = (base: string, text: string) => newSpeech(base, text).gap;

/** What the Ghost Bar shows for `edited`, begun from `base`, once the preview
 * reads `text`. */
const mergedEdit = (base: string, edited: string, text: string) => {
  const { head, gap, tail } = joinEdit(edited, base, newSpeech(base, text));
  return `${head}${gap}${tail}`;
};

describe("new speech after an edit", () => {
  // Every sign an edited number can have with every one that can be said, read by
  // overlay_edit.rs too: the bar shows what is pasted.
  const size = 256;
  for (let start = 0; start < editedNumbers.length; start += size) {
    const rows = editedNumbers.slice(start, start + size);
    test(`an edited number keeps one sign and what was said on to it (rows ${start + 1} to ${start + rows.length})`, () => {
      const wrong = rows.filter(
        ([base, edited, text, merged]) =>
          mergedEdit(base, edited, text) !== merged,
      );
      expect(wrong).toEqual([]);
    });
  }

  test("clicking later speech keeps the original correction and draft", () => {
    for (const [original, correction] of [
      ["We can", "We can't"],
      ["They wood", "They would"],
      ["We might", "We may"],
    ]) {
      let base = original;
      let edited = correction;
      for (const tail of ["ship today.", "ship today. Pack first."]) {
        const preview = `${correction} ${tail}`;
        const joined = joinEdit(edited, base, newSpeech(base, preview));
        base = (joined.base + joined.baseGap + joined.tail).trim();
        edited = joined.head + joined.gap + joined.tail;
        expect(base).toBe(`${original} ${tail}`);
        expect(edited).toBe(preview);
        const final = `${original} ${tail}`;
        expect(mergedEdit(base, edited, final)).toBe(preview);
        expect(mergedEdit(base, edited.replace("today", "soon"), final)).toBe(
          preview.replace("today", "soon"),
        );
      }
    }
  });

  test("a click keeps the corrected word and its sign with the edit", () => {
    for (const [base, edited, preview, expected] of [
      [
        "Save 15%",
        "Save 50",
        "Save 50% on every order.",
        "Save 50 on every order.",
      ],
      ["Pay €5", "Pay 5", "Pay 5€ for parking.", "Pay 5 for parking."],
      [
        "We are um",
        "We are definitely",
        "We're not leaving early.",
        "We are definitely not leaving early.",
      ],
      [
        "They are um",
        "They are probably",
        "They're not coming.",
        "They are probably not coming.",
      ],
      [
        "We are um",
        "We are definitely",
        "We are not leaving early.",
        "We are definitely not leaving early.",
      ],
      [
        "We should um",
        "We should therefore",
        "We should not approve it.",
        "We should therefore not approve it.",
      ],
      [
        'I said "stop',
        'I said "wait!',
        'I said "wait" today.',
        'I said "wait!" today.',
      ],
      [
        "He wrote (stop",
        "He wrote (wait!",
        "He wrote (wait) today.",
        "He wrote (wait!) today.",
      ],
      [
        "Please call uh",
        "Please call Vezly",
        "Please call Vezlie tomorrow.",
        "Please call Vezly tomorrow.",
      ],
      [
        "Set the volume to 5 0",
        "Set the volume to 50",
        "Set the volume to 50% please.",
        "Set the volume to 50% please.",
      ],
      [
        "I code in",
        "I code in C",
        "I code in C# every day.",
        "I code in C# every day.",
      ],
      [
        "It is late semi colon",
        "It is late",
        "It is late; we should go.",
        "It is late; we should go.",
      ],
    ]) {
      const joined = joinEdit(edited, base, newSpeech(base, preview));
      const original = joined.base + joined.baseGap + joined.tail;
      const shown = joined.head + joined.gap + joined.tail;
      expect(shown).toBe(expected);
      expect(original).not.toBe(shown);
      expect(mergedEdit(original, shown, preview + " Keep going.")).toBe(
        expected + " Keep going.",
      );
    }
  });

  // The paste reads the names of the marks with the rules for them.
  test("what is a mark by now or gone again takes no new words with it", () => {
    for (const [base, edited, text, merged] of [
      [
        "Please write quote fragile unquote",
        "Please write quote broken unquote",
        'Please write "fragile" on the box.',
        "Please write quote broken unquote on the box.",
      ],
      [
        "She wrote open quote call me close quote",
        "She wrote open quote call us close quote",
        'She wrote "call me" on paper.',
        "She wrote open quote call us close quote on paper.",
      ],
      [
        "Please type age greater than sign 18",
        "Please type age greater than sign 21",
        "Please type age > 18 in the box.",
        "Please type age greater than sign 21 in the box.",
      ],
      [
        "She said um",
        "She said",
        "She said that the report is ready.",
        "She said that the report is ready.",
      ],
      [
        "We can go go go",
        "We can go go",
        "We can go home after lunch.",
        "We can go go home after lunch.",
      ],
    ])
      expect(mergedEdit(base, edited, text)).toBe(merged);
  });

  test("nothing new after the same text", () => {
    expect(tailAfter("the quick brown", "The quick brown.")).toBe("");
  });

  test("new speech after the base", () => {
    expect(tailAfter("the quick brown", "the quick brown fox jumps")).toBe(
      "fox jumps",
    );
  });

  test("a word the later preview revised is not repeated", () => {
    expect(tailAfter("get some content", "get some context and more")).toBe(
      "and more",
    );
  });

  test("an empty base takes the whole preview", () => {
    expect(tailAfter("", "red green blue")).toBe("red green blue");
  });

  test("keeps the casing and punctuation of the tail", () => {
    expect(tailAfter("alpha beta", "Alpha, beta. Gamma, Delta!")).toBe(
      "Gamma, Delta!",
    );
  });

  test("numbers written differently count as one revised word", () => {
    expect(tailAfter("one two", "12")).toBe("");
  });

  test("a script without spaces continues inside the sentence", () => {
    expect(tailAfter("今天", "今天天气很好")).toBe("天气很好");
    expect(gapBefore("今天", "今天天气很好")).toBe("");
    expect(tailAfter("我用 Kestrel", "我用 Kestrel 写字")).toBe("写字");
    expect(gapBefore("我用 Kestrel", "我用 Kestrel 写字")).toBe(" ");
    expect(gapBefore("", "red green")).toBe(" ");
  });

  test("a word revised into another script takes no new speech with it", () => {
    for (const [base, text, tail] of [
      ["check 文件", "check file size", "size"],
      ["check 文件大小", "check file size now", "now"],
      ["check file", "check 文件大小", "大小"],
      [
        "check インターフェース",
        "check interface design now please",
        "design now please",
      ],
      ["check 文件", "check 文件 size", "size"],
      ["one 二 three", "one two three four", "four"],
    ])
      expect(tailAfter(base, text)).toBe(tail);
  });

  test("an opening mark goes with the word it opens", () => {
    expect(tailAfter("draft", "draft (日本語)")).toBe("(日本語)");
    expect(gapBefore("draft", "draft (日本語)")).toBe(" ");
    expect(tailAfter("draft", "draft「“日本」")).toBe("「“日本」");
    expect(gapBefore("draft", "draft「“日本」")).toBe("");
    expect(tailAfter("draft", 'draft "日本" now')).toBe('"日本" now');
    expect(tailAfter("今天", '"今天"天气')).toBe("天气");
    expect(tailAfter("draft", "draft(日本語)")).toBe("(日本語)");
    expect(gapBefore("draft", "draft(日本語)")).toBe("");
    expect(tailAfter("draft", "draft“日本”")).toBe("“日本”");
    expect(tailAfter("draft", "draft) 日本")).toBe("日本");
  });

  test("a word now written as one takes no new speech with it", () => {
    for (const [base, text, tail] of [
      ["visit our web site", "visit our website opens", "opens"],
      ["visit our website", "visit our web site opens", "opens"],
      ["visit our web sight", "visit our website opens", "opens"],
      [
        "visit our web sight",
        "visit our website. Opens at nine",
        "Opens at nine",
      ],
      ["the red", "the automobile", ""],
      ["we need twenty five", "we need 25 boxes", "boxes"],
      ["we need one two apples", "We need 12 apples.", ""],
    ])
      expect(tailAfter(base, text)).toBe(tail);
  });

  test("a mark that came after the edit stands before the new speech", () => {
    const marks = (base: string, edited: string, text: string) =>
      marksFor(edited, newSpeech(base, text).marks);
    expect(marks("yes", "sure", "yes, and then")).toBe(",");
    expect(marks("yes,", "sure", "yes, and then")).toBe("");
    expect(marks("yes", "sure,", "yes, and then")).toBe("");
    expect(marks("yes.", "sure.", "yes, and then")).toBe("");
    expect(marks("wait", "hold", "wait - what")).toBe(" -");
    expect(marks('say "red', 'say "blue', 'say "red" now')).toBe('"');
    expect(marks("say red", "say blue", 'say "red", now')).toBe(",");
    expect(marks("ที่", "นี่", "ที่ บ้าน")).toBe("");
  });

  test("two long texts are compared quickly", () => {
    const base = "so it goes on and on ".repeat(400);
    const began = performance.now();
    expect(tailAfter(base, `${base} the end`)).toBe("the end");
    expect(performance.now() - began).toBeLessThan(3000);
  });

  test("a new paragraph after the edit stays one", () => {
    expect(gapBefore("one two", "one two\n\nthree four")).toBe("\n\n");
    expect(gapBefore("one two", "one two. \n three")).toBe("\n");
    expect(gapBefore("one two", "one two three\n\nfour")).toBe(" ");
    expect(gapBefore("", "\n\ntwo")).toBe(" ");
  });

  test("a point in the drawn words is the same point in the text", () => {
    const text = "done\n\nnext part";
    expect(offsetInText("done", text)).toBe(4);
    expect(offsetInText("done ", text)).toBe(6);
    expect(offsetInText("done nex", text)).toBe(9);
    expect(offsetInText("done next part", text)).toBe(text.length);
    expect(offsetInText("", text)).toBe(0);
  });

  test("the two parts of a preview meet as their script does", () => {
    expect(joinPreview("red green", "blue")).toBe("red green blue");
    expect(joinPreview("今天天气", "很好")).toBe("今天天气很好");
    expect(joinPreview("我用", "Kestrel")).toBe("我用Kestrel");
    expect(joinPreview("", " red ")).toBe("red");
    expect(joinPreview("red", "")).toBe("red");
  });
});

describe("a number that went on after the edit began", () => {
  test("is taken whole when the edit left it alone", () => {
    for (const [base, edited, text, head, tail] of [
      [
        "we paid 20",
        "they paid 20",
        "we paid $20 today",
        "they paid $20",
        "today",
      ],
      [
        "we paid 20",
        "they paid (20)",
        "we paid \u20ac20.50 now",
        "they paid (\u20ac20.50)",
        "now",
      ],
      ["call at 3", "ring at 3", "call at 3:30 today", "ring at 3:30", "today"],
      ["we paid 20", "we paid 30", "we paid $20 today", "we paid $30", "today"],
      [
        "we paid 20",
        "we paid 20 each",
        "we paid $20 today",
        "we paid $20 each",
        "today",
      ],
      ["we need milk", "we want milk", "we need milk 5", "we want milk", "5"],
      [
        "we need twenty",
        "they need twenty",
        "we need 25 boxes",
        "they need 25",
        "boxes",
      ],
      [
        "we need one hundred",
        "they need one hundred",
        "we need 125 boxes",
        "they need 125",
        "boxes",
      ],
      ["twenty", "about twenty", "25 boxes", "about 25", "boxes"],
      [
        "For team 2, twenty",
        "For group 2, twenty",
        "For team 2, 20,000,000 points",
        "For group 2, 20,000,000",
        "points",
      ],
      [
        "we need twenty",
        "we need thirty",
        "we need 25 boxes",
        "we need thirty",
        "boxes",
      ],
      ["call at 3", "ring at 3", "call at 3pm today", "ring at 3pm", "today"],
      [
        "call at 3 PM",
        "ring at 3 PM",
        "call at 3:30 PM today",
        "ring at 3:30 PM",
        "today",
      ],
      [
        "we need 12500",
        "they need 12500",
        "we need 12 500 boxes",
        "they need 12 500",
        "boxes",
      ],
      ["it is 5", "that is 5", "it is -5 degrees", "that is -5", "degrees"],
      ["we need 5", "they need 5", "we need .5 cups", "they need .5", "cups"],
      ["it is 5", "that is 5", "it is -.5 now", "that is -.5", "now"],
      ["we need 5", "they need 5", "we need ,5 l", "they need ,5", "l"],
      [
        "we paid 500",
        "they paid \u20ac 500",
        "we paid $500 today",
        "they paid \u20ac 500",
        "today",
      ],
      [
        "we paid 500",
        "they paid \u20ac 500",
        "we paid 500 \u20ac today",
        "they paid \u20ac 500",
        "today",
      ],
      [
        "we paid \u20ac 5",
        "they paid \u20ac 5",
        "we paid -\u20ac5.50 today",
        "they paid -\u20ac5.50",
        "today",
      ],
      [
        "we paid 500",
        "they paid 500",
        "we paid \u20ac 500 today",
        "they paid \u20ac 500",
        "today",
      ],
      [
        "we paid 5",
        "they paid \u20ac5",
        "we paid 5.50 \u20ac today",
        "they paid \u20ac5.50",
        "today",
      ],
      [
        "we paid \u20ac 5",
        "we paid \u20ac5",
        "we paid \u20ac 5.50 today",
        "we paid \u20ac5.50",
        "today",
      ],
      [
        "we paid 5",
        "they paid 5 \u20ac",
        "we paid -\u20ac5.50 today",
        "they paid -5.50 \u20ac",
        "today",
      ],
      [
        "it was 500 \u20ac 20",
        "that was 500 \u20ac 20",
        "it was 500 \u20ac 25 times",
        "that was 500 \u20ac 25",
        "times",
      ],
      [
        "we paid 500",
        "we paid 1 500",
        "we paid $500 now",
        "we paid 1 500",
        "now",
      ],
      ["it is 20", "that is 20", "it is 20%, she", "that is 20%", "she"],
      ["it is 20", "that is (20)", "it is 20 % now", "that is (20 %)", "now"],
    ]) {
      const { before, tail: spoken, marks } = newSpeech(base, text);
      expect(settleNumber(edited, base, before, marks).head).toBe(head);
      expect(spoken).toBe(tail);
    }
  });

  test("a sign or a closing quote stays when the speech ends there", () => {
    for (const [base, edited, text, merged] of [
      ["rate 20.", "rate 21.", "rate 20.5%.", "rate 21.5%."],
      ["rate 20.", "the rate 20.", "rate 20%.", "the rate 20%."],
      ["rate 20.", "rate 21.", "rate 20.", "rate 21."],
      ["rate 20.", "rate 21.", "rate 20!", "rate 21."],
      [
        "use \u2018red",
        "try \u2018blue",
        "use \u2018red\u2019/\u2018green\u2019",
        "try \u2018blue\u2019/\u2018green\u2019",
      ],
      ["use 'red", "try 'blue", "use 'red' or not", "try 'blue' or not"],
      [
        "use 'red",
        "try blue, it's",
        "use 'red' or not",
        "try blue, it's or not",
      ],
    ])
      expect(mergedEdit(base, edited, text)).toBe(merged);
  });

  test("a number is updated wherever the edit left it", () => {
    for (const [base, edited, text, head, marks] of [
      [
        "paid 500",
        "paid \u20ac500 each",
        "paid 500 \u20ac now",
        "paid \u20ac500 each",
        "",
      ],
      [
        "paid 500",
        "paid 500, each",
        "paid 500 \u20ac now",
        "paid 500 \u20ac, each",
        "",
      ],
      [
        "paid 5",
        "paid \u20ac5 each",
        "paid 5.50 \u20ac now",
        "paid \u20ac5.50 each",
        "",
      ],
      [
        "paid 500",
        "paid 500 for 2",
        "paid 500 \u20ac now",
        "paid 500 \u20ac for 2",
        "",
      ],
      ["paid \u20ac5", "paid 5", "paid 5.50 \u20ac now", "paid 5.50", ""],
      [
        "buy 5 at 5",
        "buy 5 at 5 each",
        "buy 5 at 5.50 now",
        "buy 5 at 5.50 each",
        "",
      ],
      ["buy 5 at 5", "buy 5 each", "buy 5 at 5.50 now", "buy 5 each", ""],
      ["it is 20", "it is 20 or so", "it is 20%, she", "it is 20% or so", ","],
      ["it is 20", "it is 20", "it is 20% now", "it is 20%", ""],
      // A number the edit changed keeps a sign only right after it.
      ["paid 500", "paid 600", "paid 500 \u20ac now", "paid 600 \u20ac", ""],
      ["paid 500", "paid 20 each", "paid 500 \u20ac now", "paid 20 each", ""],
      [
        "paid 500",
        "paid 600 for 2",
        "paid 500 \u20ac now",
        "paid 600 for 2",
        "",
      ],
      ["paid 500", "paid 500 000 in", "paid $500 now", "paid 500 000 in", ""],
      ["yes", "yes sure", "yes, and", "yes sure", ","],
      // The same amount twice: only the later one can have gone on.
      [
        "paid 5 for tea and paid 5",
        "paid 5 for tea and paid 9",
        "paid 5 for tea and paid €5.50 today",
        "paid 5 for tea and paid €9.50",
        "",
      ],
      [
        "paid 5 for tea and paid 5",
        "paid 6 for tea and paid 5",
        "paid 5 for tea and paid €5.50 today",
        "paid 6 for tea and paid €5.50",
        "",
      ],
      [
        "paid 5 for tea and paid 5",
        "paid 5",
        "paid 5 for tea and paid €5.50 today",
        "paid 5",
        "",
      ],
      [
        "paid 5 for tea and paid 5",
        "paid 5",
        "paid 5 for tea and paid 5.50 € today",
        "paid 5",
        "",
      ],
    ]) {
      const speech = newSpeech(base, text);
      expect(settleNumber(edited, base, speech.before, speech.marks)).toEqual({
        head,
        marks,
      });
    }
  });

  // A click goes on from the text drawn, with `base` as where it began.
  test("a click in an edited number changes nothing that is said later", () => {
    const heard = ["20", "20.5", "-20.5", "$20.5", "20.5%", "20 kg", "20.5k"];
    const typed = ["21", "-21", "$21", "21%", "21.5", "21 kg", "30k", "thirty"];
    const later = ["20.5 now", "20.55 now", "-20.55 now", "$20.55%, then"];
    for (const edited of typed)
      for (const said of heard)
        for (const text of later) {
          // The next test: "30k" took the ".5" in, and the click took that.
          if (edited === "30k" && said === "20.5k") continue;
          const clicked = joinEdit(edited, "20", newSpeech("20", said));
          expect(mergedEdit(clicked.base, clicked.head, said)).toBe(
            mergedEdit("20", edited, said),
          );
          expect(mergedEdit(clicked.base, clicked.head, text)).toBe(
            mergedEdit("20", edited, text),
          );
        }
  });

  test("a click in an amount takes nothing from what is said later", () => {
    for (const [base, edited, heard, text, merged] of [
      ["5", "6k", "5.5k", "$5.55k today", "$6.55k today"],
      ["5", "6k", "5.5k", "$5,550.50 today", "$6,550.50 today"],
      ["5", "6,500", "$5,000.00", "$5,050 today", "$6,500 today"],
      ["20.5", "6", "$20.5k", "$20,500.50 today", "$6,000.50 today"],
    ]) {
      const { head, base: begun } = joinEdit(
        edited,
        base,
        newSpeech(base, heard),
      );
      expect(mergedEdit(base, edited, text)).toBe(merged);
      expect(mergedEdit(begun, head, text)).toBe(merged);
    }
  });

  test("a typed k stays after a click when the speech takes its own back", () => {
    const { head, base } = joinEdit("30k", "20", newSpeech("20", "20.5k"));
    expect(head).toBe("30.5k");
    for (const text of ["20.5k now", "20,500 now", "20.5 now"])
      expect(mergedEdit(base, head, text)).toBe("30.5k now");
  });

  test("a click after the word for a currency loses nothing said later", () => {
    for (const [base, edited, clicked, later, merged] of [
      [
        "Up $5",
        "Up 6",
        "Up 5 dollars",
        "Up $5.25 for dues",
        "Up 6 dollars for dues",
      ],
      [
        "Up 20%",
        "Up 25",
        "Up 20 percent",
        "Up 20.5% of it",
        "Up 25 percent of it",
      ],
      [
        "Up 2M",
        "Up 3M",
        "Up 2 million",
        "Up 2.5M for dues",
        "Up 3.5M for dues",
      ],
    ]) {
      const { tail, ...speech } = newSpeech(base, clicked);
      const drawn = joinEdit(edited, base, { ...speech, tail });
      const from = drawn.base + (tail && drawn.baseGap + tail);
      const shown = drawn.head + drawn.gap + tail;
      expect(mergedEdit(from, shown, later)).toBe(merged);
    }
  });

  test("a click in a changed amount or time loses nothing said later", () => {
    for (const [base, edited, clicked, text, merged] of [
      [
        "Pay $5",
        "Pay $6,000",
        "Pay $5k",
        "Pay $5k today please",
        "Pay $6,000 today please",
      ],
      // The "PM" after a sign is there once.
      ["Pay 5%", "Pay 6", "Pay 5:30 PM", "Pay 5:30 PM now", "Pay 6:30 PM now"],
      ["Pay $5", "Pay $6", "Pay $5k", "Pay $5,500 today.", "Pay $6,500 today."],
      [
        "Pay $5",
        "Pay $6",
        "Pay $5000",
        "Pay $5,000.50 today.",
        "Pay $6,000.50 today.",
      ],
      ["Pay 5", "Pay 6k", "Pay $5.50", "Pay $5,500 now", "Pay $6.5k now"],
      ["Pay 5", "Pay 6k", "Pay 5.5", "Pay $5,000.50 now", "Pay $6,000.50 now"],
      ["Pay 5", "Pay 6,000", "Pay 5.5", "Pay $5,500 now", "Pay $6,500 now"],
      ["At 5:30", "At 6:30", "At 535", "At 535 PM now", "At 6:35 PM now"],
      ["Pay 5", "Pay 6,500", "Pay 5.5", "Pay $5,500 now", "Pay $6,500 now"],
      [
        "Meet at 5",
        "Meet at 6",
        "Meet at 5 pm",
        "Meet at 17:00 Friday after work.",
        "Meet at 6 pm Friday after work.",
      ],
      // A click into the second number of a sum doesn't say the first again.
      [
        "What is 5 plus",
        "What is 5 times",
        "What is 5+3?",
        "What is 5+3 today?",
        "What is 5 times 3 today?",
      ],
      [
        "Is it 12 divided by",
        "Is it 12 times",
        "Is it 12/3?",
        "Is it 12/3 or more?",
        "Is it 12 times 3 or more?",
      ],
    ]) {
      const drawn = joinEdit(edited, base, newSpeech(base, clicked));
      expect(mergedEdit(drawn.base, drawn.head, text)).toBe(merged);
    }
  });

  test("a number that goes on in digits loses no word and doubles none", () => {
    const grown: [string, string[]][] = [
      ["5 million", ["5,500,000", "$5.5M", "5,500,600"]],
      ["$5 million", ["$5,500,000", "$5.5M"]],
      ["2 million", ["2,500,000", "2.5M", "2.5 million"]],
      ["3 point", ["3.14", "3.14159265"]],
      ["555 zero", ["555-0123", "5550123"]],
      ["5 thousand", ["5,500", "5.5k"]],
      ["5 hundred", ["550", "500,000"]],
    ];
    const wrong: string[] = [];
    const check = (merged: string) => {
      if (!/^Sales hit .*\d.* users today\.$/u.test(merged)) wrong.push(merged);
      if (merged.split("users").length !== 2) wrong.push(merged);
    };
    for (const [number, forms] of grown) {
      const base = "Costs hit " + number;
      for (const own of [number, "about " + number, "50", "3,500,000"]) {
        const edited = "Sales hit " + own;
        for (const said of forms) {
          const text = "Costs hit " + said + " users today.";
          check(mergedEdit(base, edited, text));
          // The same after a click in the bar, with and without a word said.
          for (const clicked of forms)
            for (const more of ["", " users"]) {
              const speech = newSpeech(base, "Costs hit " + clicked + more);
              const { tail } = speech;
              const drawn = joinEdit(edited, base, speech);
              const from = drawn.base + (tail && drawn.baseGap + tail);
              const shown = drawn.head + drawn.gap + tail;
              check(mergedEdit(from, shown, text));
            }
        }
      }
    }
    expect(wrong).toEqual([]);
  });

  test("a symbol said after the edit joins the word it was said with", () => {
    for (const [base, edited, text, merged] of [
      [
        "This is a function",
        "That is a function",
        "This is a function/API call.",
        "That is a function/API call.",
      ],
      ["name user", "call user", "name user_id here", "call user_id here"],
      ["a well", "one well", "a well-known fact", "one well-known fact"],
      // A full stop was only where the speech had stopped.
      [
        "This is a function.",
        "That is a function",
        "This is a function/API call.",
        "That is a function/API call.",
      ],
      [
        "This is a function.",
        "That is a function.",
        "This is a function/API call.",
        "That is a function/API call.",
      ],
      [
        "see example.",
        "see sample",
        "see example.com now",
        "see sample.com now",
      ],
      [
        "see example.",
        "see sample.",
        "see example.com now",
        "see sample.com now",
      ],
      [
        "see a well-",
        "see one good-",
        "see a well-known",
        "see one good-known",
      ],
      // Two numbers of a sum, and one number.
      [
        "the answer is 5",
        "the answer is 6",
        "the answer is 5+2",
        "the answer is 6+2",
      ],
      ["we need 5", "we need 5 today", "we need 5+2", "we need 5 today+2"],
      ["it is 2", "it was 2", "it is 2.5 now", "it was 2.5 now"],
      ["it is 5", "it is 6", "it is 5\u00d72", "it is 6\u00d72"],
      ["it is 5", "it is 6", "it is 5\u00f72", "it is 6\u00f72"],
      ["it is 5", "it is 6", "it is 5\u22122", "it is 6\u22122"],
      ["this is page", "that is page", "this is page/5", "that is page/5"],
      ["run", "please run", "run /compact now", "please run /compact now"],
      // Seen joined and heard apart since: nothing new.
      [
        "it is a well-known",
        "it was well-known",
        "it is a well known",
        "it was well known",
      ],
      // The operator of a sum is no part of the number before it.
      ["we need 5", "we need 5 today", "we need 5 + 2", "we need 5 today + 2"],
      ["we need 5", "we want 5", "we need $5 + 2", "we want $5 + 2"],
    ]) {
      expect(mergedEdit(base, edited, text)).toBe(merged || edited);
    }
  });

  // The same edits as in overlay_edit.rs.
  test("a mark of the edit and the rest of a number are kept", () => {
    for (const [base, edited, text, merged] of [
      // Another guess at the end of a sentence is no symbol.
      ["Ready?", "Go!", "Ready. Next step.", "Go! Next step."],
      ["Ready?", "Go", "Ready. Next step.", "Go Next step."],
      ["Ready.", "Go!", "Ready: next step.", "Go! next step."],
      // What was said on to a number the edit changed.
      ["Pay 5", "Pay 6", "Pay 5/2 today", "Pay 6/2 today"],
      ["Pay 5", "Pay 6", "Pay 5/2", "Pay 6/2"],
      ["Pay 5", "Pay 6", "Pay $5.50 today", "Pay $6.50 today"],
      ["Pay 5", "Pay $6", "Pay 5.50 today", "Pay $6.50 today"],
      ["Pay 5.", "Pay 6!", "Pay 5.50 today", "Pay 6.50! today"],
      ["it is 20", "it is 21", "it is 20.5% now", "it is 21.5% now"],
      ["call at 4", "call at 5", "call at 4:30 PM", "call at 5:30 PM"],
      // One the edit wrote out, took away or put another word after.
      ["Pay 5", "Pay 6.5", "Pay 5/2 today", "Pay 6.5 today"],
      ["Pay 5", "Pay them", "Pay 5/2 today", "Pay them today"],
      ["Pay 5", "Pay 6 people", "Pay 5/2 today", "Pay 6 people today"],
      ["Pay 5", "Pay 6", "Pay 55 today", "Pay 6 today"],
      // A symbol after a mark that closes a pair, or before one that opens it.
      ["Use (red)", "Try (blue)", "Use (red)/green", "Try (blue)/green"],
      [
        "Use (red).",
        "Try blue",
        "Use (red)/(green) now",
        "Try blue/(green) now",
      ],
      ['Use "red"', 'Try "blue"', 'Use "red"/"green"', 'Try "blue"/"green"'],
      ["Use (5)", "Try (6)", "Use (5)/2 now", "Try (6)/2 now"],
      ["it is 20", "it is 21%", "it is 20.5% now", "it is 21.5% now"],
      // The sign the edit wrote is the only one.
      [
        "In 2024, 24",
        "In 2024, 25%",
        "In 2024, 24.5% voted",
        "In 2024, 25.5% voted",
      ],
      [
        "it is 20",
        "it is 21\u00b0",
        "it is 20.5\u00b0C now",
        "it is 21.5\u00b0C now",
      ],
      [
        "it is 20\u00b0",
        "it is 21\u00b0",
        "it is 20.5\u00b0C now",
        "it is 21.5\u00b0C now",
      ],
      [
        "it is 20",
        "it is 21\u20ac",
        "it is 20.5\u066a now",
        "it is 21.5\u20ac now",
      ],
      [
        "it is 20",
        "it is 21\u20ac",
        "it is 20.5\uff05 now",
        "it is 21.5\u20ac now",
      ],
      [
        "it is 20",
        "it is 21\u066a",
        "it is 20.5\u066a now",
        "it is 21.5\u066a now",
      ],
      ["it is 20", "it is 21\u20ac", "it is 20.5%", "it is 21.5\u20ac"],
      ["it is 20", "it is 21€", "it is 20.5% now", "it is 21.5€ now"],
      ["it is 20", "it is 21€", "it is 20% now", "it is 21€ now"],
      ["it is 20", "it is $21", "it is 20% now", "it is $21 now"],
      ["it is 20", "it is 21%", "it is 20.50 € now", "it is 21.50% now"],
      ["it is 20.", "it is 21", "it is 20.5% now", "it is 21.5% now"],
      ["it is 20.", "it is 21.", "it is 20.5% now", "it is 21.5% now"],
      ["it is 20", "it is 21 €", "it is 20.50 € now", "it is 21.50 € now"],
      ["Use red", "Try blue", "Use red/‘green’ now", "Try blue/‘green’ now"],
      ["Use red", "Try blue", "Use red/'green' now", "Try blue/'green' now"],
      ["Use 'red'", "Try 'blue'", "Use 'red'/'green'", "Try 'blue'/'green'"],
      ["Use (red)", "Try (blue)", "Use red/(green)", "Try (blue)/(green)"],
      ["Use (5)", "Try (5)", "Use (5)/2", "Try (5)/2"],
      ["Ready.", "Go!", "Ready... Next step.", "Go! Next step."],
      ["Ready.", "Go!", "Ready… Next step.", "Go! Next step."],
    ])
      expect(`${text} | ${mergedEdit(base, edited, text)}`).toBe(
        `${text} | ${merged}`,
      );
  });

  test("the text an edit began from ends in its full stop once", () => {
    for (const base of ["see example.", "see example"]) {
      const speech = newSpeech(base, "see example.com now");
      const from = withoutGuess(base, speech.guess);
      const { head, marks } = settleNumber(
        from,
        base,
        speech.before,
        speech.marks,
      );
      expect(`${head}${marksLeft(head, marks)}${speech.tail}`).toBe(
        "see example.com now",
      );
    }
  });

  // The same words as in overlay_edit.rs.
  test("a symbol said after any word joins it", () => {
    for (const word of [
      "function",
      "C++",
      "5",
      "$5",
      "20%",
      "it's",
      "(this)",
      "'this'",
    ])
      for (const joint of ["/", "+", "_", "@", " + ", " = ", " - ", "\u00d7"])
        for (const tail of ["API", "2", "$2", "20%"]) {
          // "5/20" is one number, and keeps the full stop of the edit.
          if (/\d$/.test(word) && /^\d/.test(tail) && joint === "/") continue;
          for (const guess of ["", ".", "?", ",", "..."])
            for (const end of ["", guess]) {
              const base = `This is a ${word}${guess}`;
              const got = mergedEdit(
                base,
                `That is a ${word}${end}`,
                `This is a ${word}${joint}${tail} today`,
              );
              expect(`${base} | ${end} | ${got}`).toBe(
                `${base} | ${end} | That is a ${word}${joint}${tail} today`,
              );
            }
        }
  });

  test("a symbol the number brought is not written twice", () => {
    for (const [head, marks, left] of [
      ["that is 20%", "%,", ","],
      ["that is 20%", "%", ""],
      ["that is 20%.", "%", ""],
      ["that is 30", "%,", "%,"],
      ["they paid \u20ac 500", " \u20ac", ""],
      ["they paid \u20ac 500", " \u20ac,", ","],
      ["that is 20%", " %", ""],
      ["sure", ",", ","],
    ]) {
      expect(marksLeft(head, marks)).toBe(left);
      expect(marksFor(head, marks)).toBe(left);
    }
  });

  test("no mark stands before the first word of an emptied edit", () => {
    expect(marksFor("", ",")).toBe("");
  });

  test("said in up to eight words takes no word after it", () => {
    for (const [said, digits] of [
      ["one hundred and twenty five", "125"],
      ["twelve thousand three hundred and forty five", "12345"],
    ])
      expect(
        newSpeech(`we need ${said}`, `we need ${digits} boxes today`).tail,
      ).toBe("boxes today");
  });
});
