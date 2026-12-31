// The overlay's side of "edit the live text": which part of the newest preview
// is new speech beyond the text the user clicked into (mirrors `cut` in
// src-tauri/src/overlay_edit.rs, which does the same on the final decode), and
// the caret and keyboard handling of the edit box.

interface Word {
  key: string;
  /** What a number is worth, however it is written: "5000" for "5k" and "5,000".
   * The key of any other word. */
  amount: string;
  /** The word in it that says how much of a number there is: "million". */
  scale?: string;
  start: number;
  /** Whether a mark ends a sentence or a part of one right before it. */
  begins: boolean;
  /** How many characters of a script written without spaces stand in a row up
   * to and with this one, as many as one word can have; 0 for a spaced word. */
  run: number;
  /** How many of them a spaced word can turn into. More could be speech that
   * came after it, and losing that is worse than repeating a character. */
  taken: number;
  /** Whether it has a sign, a space between them or not: "20%", "20 €". */
  signed: boolean;
}

// Currency signs, then the percent, per mille and degree signs, as every script
// writes them (mirrors `CURRENCIES` and `UNITS` in overlay_edit.rs).
const CURRENCIES =
  "$\\u00a2-\\u00a5\\u058f\\u060b\\u09f2\\u09f3\\u0e3f\\u17db\\u20a0-\\u20cf\\ufdfc\\ufe69\\uff04\\uffe0\\uffe1\\uffe5\\uffe6";
const UNIT_SIGNS =
  "%\\u2030\\u00b0\\u0609\\u060a\\u066a\\u2103\\u2109\\ufe6a\\uff05\\u{1fffe}\\u{1ffff}";
// One that belongs to the number beside it.
const SIGN = `[${CURRENCIES}${UNIT_SIGNS}]`;

const HAS_SIGN = new RegExp(SIGN, "u");

// "°C" and "°F" are signs too, not words. Each stands as one character while
// texts are compared, as long as what it stands for, so every place in the text
// stays the same (mirrors `folded` in overlay_edit.rs). No text has these two:
// Unicode keeps them for use inside a program. The unit ends where no Latin
// letter follows ("20°Cです").
const DEGREES: Record<string, string> = {
  "\u00b0C": "\u{1fffe}",
  "\u00b0F": "\u{1ffff}",
};
// A number and the word that says how much of it there is are one word too:
// "2 million" is "2M" or "2,300,000" in the next preview. A third one of those
// characters stands for the space between them.
const HELD = "\ufdd2";
// Those words and the power of ten each stands for (mirrors `SCALE_WORDS` in
// overlay_edit.rs). "Point" begins what the next preview has in the number: "3
// point" is "3.14".
const SCALE_WORDS: [number, string][] = [
  [2, "hundred hundreds"],
  [0, "point"],
  [3, "thousand thousands tausend duizend tusen tusind tuhat tuhatta"],
  [3, "mil mille mila mii mie"],
  [3, "тысяча тысячи тысяч тисяча тисячі тисяч"],
  [6, "million millions millionen miljoen miljoner miljon millioner mn mio"],
  [6, "millón millones milione milioni milhão milhões milion miliony milionów"],
  [
    6,
    "milión milióny miliónů milionu miljoona miljoonaa milyon millió milioane",
  ],
  [6, "миллион миллиона миллионов мільйон мільйони мільйонів млн mln מיליון"],
  [
    9,
    "billion billions milliard milliards milliarde milliarden miliardo miliardi",
  ],
  [
    9,
    "miljard miljarder milliarder miliard miliardy miliardów miliarda miliardů",
  ],
  [9, "bilhão bilhões milyar миллиард миллиарда миллиардов мільярд мільярди"],
  [9, "мільярдів млрд מיליארד mrd mld bn"],
  [12, "trillion trillions trilhão trilhões trilyon триллион триллиона"],
  [12, "триллионов tn"],
];
const POWERS = new Map(
  SCALE_WORDS.flatMap(([power, list]) =>
    list.split(" ").map((word) => [word, power] as const),
  ),
);
const COUNTED = new RegExp(
  `(?<=\\p{N}) (?=(?:${[...POWERS.keys()].join("|")})(?![\\p{L}\\p{M}\\p{N}'\u2019-]))`,
  "giu",
);
// "$5 M" is written that way too, but "5 m" is five meters.
const LETTERED = /(?<=\p{N}) (?=[kKMB](?![\p{L}\p{M}\p{N}'\u2019&-]))/gu;
const folded = (text: string): string =>
  text
    .replace(
      /\u00b0[CF](?![A-Za-z0-9\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u024f])/gu,
      (sign) => DEGREES[sign],
    )
    .replace(COUNTED, HELD)
    .replace(LETTERED, HELD);
const unfolded = (text: string): string =>
  text
    .replace(/[\u{1fffe}\u{1ffff}]/gu, (sign) =>
      sign === DEGREES["\u00b0C"] ? "\u00b0C" : "\u00b0F",
    )
    .replace(/\ufdd2/gu, " ");
/** `parts` as they are written. */
const written = <T extends Record<string, string>>(parts: T): T =>
  Object.fromEntries(
    Object.entries(parts).map(([name, text]) => [name, unfolded(text)]),
  ) as T;
// The sign that says more than a "°" does.
const SCALE = new RegExp("^\\s*[\\u2103\\u2109\\u{1fffe}\\u{1ffff}]", "u");

// A character of a script written without spaces, or CJK punctuation: a word by
// itself (mirrors `is_unspaced` in src-tauri/src/audio_toolkit/chunking.rs).
const UNSPACED =
  "[\\p{Script=Han}\\p{Script=Hiragana}\\p{Script=Katakana}\\p{Script=Bopomofo}\\p{Script=Thai}\\p{Script=Lao}\\p{Script=Khmer}\\p{Script=Myanmar}\\u30fb\\u30fc\\u3000-\\u303f\\uff00-\\uffef]";
// A sign is never one by itself, nor is a digit: "￥21" is one word, as "$21" is.
const ALONE = `(?!${SIGN}|[\\uff10-\\uff19])${UNSPACED}`;
const UNITS = new RegExp(`${ALONE}|(?:(?!${ALONE})\\S)+`, "gu");

// The letters that say whose currency it is: "US$20" (mirrors `COUNTRY` in
// overlay_edit.rs).
const COUNTRY =
  "(?:US|CA?|AU?|NZ|HK|NT|SG?|R|MX|CN|JP|UK|BR|CL|CO|AR|TT|JM?|RD|FJ|BZ?|Z)";
// An amount's sign begins a word of its own: "Pay$50" is "Pay" and "$50", and
// "US$50" is one word.
const BEFORE_AMOUNT = new RegExp(
  `(?<=[\\p{L}\\p{M}])(?<!(?<![\\p{L}\\p{M}\\p{N}])${COUNTRY})(?=[${CURRENCIES}]\\p{N})`,
  "u",
);
const COUNTRY_BEFORE = new RegExp(
  `(?<![\\p{L}\\p{M}\\p{N}])${COUNTRY}(?=[${CURRENCIES}]\\p{N})`,
  "u",
);

// The same with a space before the number: "US$ 20".
const COUNTRY_SPACED = new RegExp(
  `(?<![\\p{L}\\p{M}\\p{N}])${COUNTRY}(?=[${CURRENCIES}]$)`,
  "u",
);

const IS_UNSPACED = new RegExp(`^${ALONE}`, "u");

// The longest run of such characters that can be one word: a katakana word is
// long, a Chinese one is not.
const LONGEST_RUN = 12;
const longestWord = (char: string): number => {
  if (!IS_UNSPACED.test(char)) return 0;
  if (/^[\u30a0-\u30ff\uff66-\uff9f]/.test(char)) return LONGEST_RUN;
  if (/^[\u0e00-\u0eff\u1000-\u109f\u1780-\u17ff]/.test(char)) return 6;
  return 3;
};

// A mark that opens what comes after it. A straight quote does where nothing
// stands before it (mirrors `opens` in overlay_edit.rs).
const OPENS =
  /^[([{\u00ab\u00bf\u00a1\u2018\u201c\u201e\u3008\u300a\u300c\u300e\u3010\u3014\u3016\u3018\u301d\uff08\uff3b\uff5b\uff62]+$/u;
const opens = (mark: string, first: boolean) =>
  OPENS.test(first ? mark.replace(/["']/g, "(") : mark);
const OPENING_END = new RegExp(`${OPENS.source.slice(1)}`, "u");

// The pieces `text` is matched in. "draft(" before an unspaced character is
// two: the mark opens that one.
function* units(text: string): Generator<{ unit: string; index: number }> {
  for (const { 0: whole, index: from } of text.matchAll(UNITS)) {
    let index = from;
    for (const unit of whole.split(BEFORE_AMOUNT)) {
      const next = text.slice(index + unit.length, index + unit.length + 2);
      const at =
        !IS_UNSPACED.test(unit) && IS_UNSPACED.test(next)
          ? unit.search(OPENING_END)
          : -1;
      if (at > 0) yield { unit: unit.slice(0, at), index };
      const start = Math.max(at, 0);
      yield { unit: unit.slice(start), index: index + start };
      index += unit.length;
    }
  }
}

// Where a spoken symbol joins two words ("function/API", "20%+$5"), the letter
// before it, an amount's sign and the marks that close or open a pair included
// (mirrors `JOINT` in overlay_edit.rs).
const JOINS = "[/\\\\_\\-.@+=&#*|~:<>\\u00d7\\u00f7\\u2212]+";
const UNIT_SIGN = `[${CURRENCIES}${UNIT_SIGNS}]?`;
// The marks of a pair, whichever way around a language has its quotes.
const CLOSERS =
  "[)\\]}\"'\\u2018\\u2019\\u201c\\u201d\\u00ab\\u00bb\\uff09\\u300d\\u300f]*";
const OPENERS =
  "[(\\[{\"'\\u2018\\u2019\\u201a\\u201c\\u201d\\u201e\\u00ab\\u00bb\\u00bf\\u00a1\\uff08\\u300c\\u300e]*";
const BEFORE_JOINT = `[\\p{L}\\p{N}\\p{M}]${UNIT_SIGN}${CLOSERS}`;
const JOINT = new RegExp(
  `${BEFORE_JOINT}${JOINS}(?=${OPENERS}${UNIT_SIGN}[\\p{L}\\p{N}])`,
  "gu",
);
const JOINT_END = new RegExp(`${BEFORE_JOINT}(${JOINS})$`, "u");
// Nothing but a symbol said between two words, a space before it or not.
const ONLY_JOINS = new RegExp(`^\\s*${JOINS}$`, "u");
// Marks the preview can end in only because the speech stopped there.
const GUESSED_END = /[.,!?;:\u2026]+$/u;

// A mark after a word, as a script written without spaces has it too.
const SENTENCE_MARK =
  /[.,!?;:\u2026\u3001\u3002\uff01\uff0c\uff0e\uff1a\uff1b\uff1f]$/u;

const DOTTED_END = /(?<![\p{L}\p{M}])[ap]\.m$/iu;
const DOTTED_HALF = /^[^\p{L}]*[ap]\.m(?:\.[^\p{L}\p{N}]*)?$/iu;

/** The words of `unit`, each with the symbol that joins it to the next. A
 * number stays whole ("2.5", "3:30"), but not a sum ("5+2"), and so does
 * "p.m.". */
function* splitJoined(unit: string, index: number) {
  if (DOTTED_HALF.test(unit)) {
    yield { unit, index };
    return;
  }
  let from = 0;
  for (const { 0: joint, index: at } of unit.matchAll(JOINT)) {
    const to = at + joint.length;
    if (/^\p{N}[.:/-]+$/u.test(joint) && /^\p{N}/u.test(unit.slice(to)))
      continue;
    yield { unit: unit.slice(from, to), index: index + from };
    from = to;
  }
  yield { unit: unit.slice(from), index: index + from };
}

/** The words of `text` for a cut in it, which can fall between two that a
 * symbol joins: the second of them can be new speech. */
const cutWords = (text: string) =>
  wordsOf(
    [...units(text)].flatMap(({ unit, index }) => [
      ...splitJoined(unit, index),
    ]),
    text,
  );

const words = (text: string) => wordsOf(units(text), text);

/** The digits of "2 million", "2.3M" or "$2.5 million" in full, as those of
 * "2,300,000" are. */
const inFull = (unit: string): string | undefined => {
  const [, digits, tail = "", letters] =
    /^[^\p{L}\p{N}]*([0-9]+)(?:[.,]([0-9]+))?(\ufdd2\p{L}+|M|B|T|[mbt]n)(?![\p{L}\p{N}])/u.exec(
      unit,
    ) ?? [];
  const scale = letters ? scaleOf(letters) : 0;
  if (!scale || tail.length > scale) return undefined;
  return digits + tail.padEnd(scale, "0");
};

// Lowercase alphanumerics of each word; words with none are skipped, and marks
// that open a word go with it.
function wordsOf(
  parts: Iterable<{ unit: string; index: number }>,
  text: string,
): Word[] {
  const out: Word[] = [];
  // Where the word before ends, and how long one like it can be.
  let last = { end: 0, longest: 0 };
  // Opening marks right before this word: where they start and end.
  let open: { start: number; end: number } | null = null;
  // Whether a sign by itself stands right before this word.
  let signBefore = false;
  for (const { unit, index } of parts) {
    const isSpaced = /^[^\S\n]+\p{N}/u.test(text.slice(index + unit.length));
    const said = unit.replace(isSpaced ? COUNTRY_SPACED : COUNTRY_BEFORE, "");
    const key =
      inFull(said) ??
      said.replace(/[^\p{Alphabetic}\p{N}]/gu, "").toLowerCase();
    const start: number = open?.end === index ? open.start : index;
    const joined = start !== index;
    open = null;
    if (!key) {
      const first = joined || /(^|\s)$/u.test(text.slice(0, index));
      if (opens(unit, first)) open = { start, end: index + unit.length };
      signBefore = HAS_SIGN.test(unit);
      const before = out[out.length - 1];
      if (signBefore && before) before.signed = true;
      continue;
    }
    const longest = longestWord(unit);
    const joins = last.end === index && last.longest === longest;
    const before = joins ? (out[out.length - 1]?.run ?? 0) : 0;
    const run = Math.min(before + 1, longest);
    out.push({
      key,
      amount: amountOf(said) ?? key,
      scale: /\ufdd2(\p{L}+)/u.exec(said)?.[1].toLowerCase(),
      start,
      begins: beginsClause(text.slice(Math.max(0, start - 8), start)),
      run,
      taken: Math.min(run, Math.floor((longest * 2) / 3)),
      signed: signBefore || HAS_SIGN.test(unit),
    });
    signBefore = false;
    last = { end: index + unit.length, longest };
  }
  return out;
}

/** Whether a mark ends a sentence or a part of one at the end of `before`. */
const beginsClause = (before: string) =>
  /[.,;:!?\u2026]["')\]\u2019\u201d]*\s+$/u.test(before);

/** The words that are a number by themselves, with it in digits. */
const NUMERALS = new Map([
  ..."zero one two three four five six seven eight nine ten eleven twelve"
    .concat(" thirteen fourteen fifteen sixteen seventeen eighteen nineteen")
    .split(" ")
    .map((word, count): [string, string] => [word, `${count}`]),
  ..."twenty thirty forty fifty sixty seventy eighty ninety"
    .split(" ")
    .map((word, i): [string, string] => [word, `${i + 2}0`]),
  // "Five and a half" is "5.5".
  ["half", "5"],
  ["oh", "0"],
]);
/** All that a number in digits can still be said in, besides more digits. */
const NUMBER_PARTS = new Set([
  ...NUMERALS.keys(),
  ..."and a an to quarter point minus hundred thousand million".split(" "),
  ..."billion trillion dollar dollars cent cents euro euros".split(" "),
  ..."pound pounds percent degrees".split(" "),
]);
/** The most of them. */
const MOST_PARTS = 8;

/** Whether words `from` up to `to` of `list` are the number `whole` as it was
 * put down before all of it was said: "2 million 300" of "2,300,000", "5 30" of
 * "5:30", "5 dollars and 25" of "$5.25" (mirrors `are_parts_of` in
 * overlay_edit.rs). */
const arePartsOf = (
  list: Word[],
  from: number,
  to: number,
  whole: Word,
): boolean => {
  const digits = /^\p{N}+/u.exec(whole.key)?.[0];
  if (!digits || whole.run !== 0 || to - from < 2) return false;
  let at = 0;
  for (let i = from; i < to; i++) {
    const { key, run, begins } = list[i];
    if (run !== 0 || (begins && i > from)) return false;
    const [, typed = "", letters = ""] = /^(\p{N}*)(\p{L}*)$/u.exec(key) ?? [];
    if (!typed && !letters) return false;
    if (letters && !NUMBER_PARTS.has(letters)) return false;
    const number = typed || (NUMERALS.get(letters) ?? "");
    if (!number) {
      if (i === from) return false;
      continue;
    }
    if (i === from && number.length > digits.length) return false;
    // The zeros of "300" give way to what comes next.
    const said = number.replace(/(?!^)0+$/, "");
    const place = digits.indexOf(said, at);
    if (place < 0 || (i === from && place > 0)) return false;
    at = place + said.length;
  }
  return true;
};

/** The rest of what a number is said in: what each word puts after the digits
 * before it, or `null` for one that only parts them. */
const SAID_WITH = new Map<string, string | null>([
  ..."first second third fourth fifth sixth seventh eighth ninth tenth"
    .split(" ")
    .map((word, i): [string, string] => [word, `${i + 1}`]),
  ["quarter", "25"],
  ..."point minus plus times percent degrees dollar dollars cent cents"
    .concat(" euro euros pound pounds am pm")
    .split(" ")
    .map((word): [string, null] => [word, null]),
]);
/** Those that stand in a number only between two of its words. */
const LINKS = new Set(["and", "a", "an"]);
/** What an "and" goes on with: "20 dollars and 25 cents", "2 and a half". */
const PARTS = new Set(["half", "quarter", "cent", "cents"]);
/** Whether `key` begins a number, or goes on with one. */
const isOfNumber = (key: string): boolean =>
  /^\p{N}/u.test(key) ||
  NUMERALS.has(key) ||
  SAID_WITH.has(key) ||
  POWERS.has(key);

/** For each of `list`, how many words of one number stand up to and with it, 0
 * for a word of none: 1 and 2 for "five hundred". */
const inNumbers = (list: Word[]): number[] => {
  const out = list.map(() => 0);
  list.forEach(({ key, run, begins }, i) => {
    if (run !== 0) return;
    const before = begins ? 0 : (out[i - 1] ?? 0);
    if (isOfNumber(key)) out[i] = before + 1;
    else if (before > 0 && LINKS.has(key)) {
      const [last, next] = [list[i - 1].key, list[i + 1]?.key ?? ""];
      // "Ten dollars and twenty five cents" is one amount.
      const rest = list.slice(i + 1);
      const end = rest.findIndex((word) => !isOfNumber(word.key));
      const isHalved =
        PARTS.has(next) ||
        PARTS.has(list[i + 2]?.key ?? "") ||
        rest
          .slice(0, end < 0 ? undefined : end)
          .some((word) => PARTS.has(word.key));
      // "5 and 7 more" is two of them, "a hundred and 7" is one.
      if (isHalved || (POWERS.has(last) && isOfNumber(next)))
        out[i] = before + 1;
    }
  });
  return out;
};

/** More than anyone says, and little enough to count with. */
const MOST_COUNTED = 1e15;

/** The digits words `from` up to `to` of `list` are written in, the same for a
 * number however it is said: "2025" for "$20.25" and "twenty dollars and 25
 * cents" (mirrors `digits_of` in overlay_edit.rs). */
const digitsOf = (list: Word[], from: number, to: number): string => {
  let out = "";
  // The number so far: what is over, its last part, and how much can be added.
  let [whole, part, room] = [0, 0, 0];
  let typed = "";
  const flush = () => {
    if (typed) out += typed;
    else if (whole + part > 0) out += whole + part;
    [whole, part, room, typed] = [0, 0, 0, ""];
  };
  for (let i = from; i < to; i++) {
    const { key, amount } = list[i];
    const digits = /^\p{N}/u.test(key) && amount.replace(/[^\p{N}]/gu, "");
    if (whole + part > MOST_COUNTED || /[^0-9]/.test(digits || "")) return "";
    const power = POWERS.get(key) ?? 0;
    if (digits) {
      if (whole > 0 && part === 0 && digits.length <= 3) part = Number(digits);
      else {
        flush();
        typed = digits;
        part = Number(digits);
      }
      room = 0;
    } else if (power > 0) {
      const times = 10 ** power;
      typed = "";
      if (power === 2) part = (part || 1) * times;
      else [whole, part] = [whole + (part || 1) * times, 0];
      room = power === 2 ? 100 : times;
    } else if (NUMERALS.has(key) || SAID_WITH.get(key)) {
      const said = NUMERALS.get(key) ?? SAID_WITH.get(key) ?? "";
      const value = Number(said);
      if (key === "half" || key === "quarter" || value >= room || value === 0) {
        flush();
        if (value === 0) out += "0";
      }
      if (key === "half" || key === "quarter") out += said;
      else part += value;
      room = value >= 20 ? 10 : 0;
    } else if (!LINKS.has(key)) flush();
  }
  flush();
  return out;
};

/** Whether `key` only parts a number or ends one: "point" or "dollars". */
const isPartOnly = (key: string) => SAID_WITH.get(key) === null;
/** Whether words `from` up to and with `to` of `list` have a sign or a word for
 * one. */
const hasPart = (list: Word[], from: number, to: number) =>
  list
    .slice(from, to + 1)
    .some(
      ({ key, signed }) => signed || isPartOnly(key) || /\p{N}\p{L}/u.test(key),
    );

/** The most words one word is written as ("web site"). */
const MOST_JOINED = 3;

/** The most words a number in digits is said in, 0 for another word: "25" is
 * "twenty five", "125" is "one hundred and twenty five". */
const mostSaidIn = ({ key, signed }: Word): number => {
  if (!/^\p{N}+$/u.test(key)) return 0;
  const digits = [...key].length;
  const most = digits > 2 ? 2 * digits - 1 : digits;
  // And the word that is its sign now: "twenty five percent".
  return Math.min(most + (signed ? 1 : 0), LONGEST_RUN - 1);
};

const hasNoDigit = ({ key, run }: Word) => run === 0 && !/\p{N}/u.test(key);

/** Whether words `from` up to `to` of `list` written as one word are `whole`.
 * Asked for every pair of words, so it copies nothing. */
const spells = (list: Word[], from: number, to: number, whole: string) => {
  let at = 0;
  for (let i = from; i < to; i++) {
    const { key, run } = list[i];
    if (run !== 0 || !whole.startsWith(key, at)) return false;
    at += key.length;
  }
  return at === whole.length;
};

/** The words written short on to the one before them, with how they are then. */
const SHORT = new Map([
  ["am", "m"],
  ["are", "re"],
  ["is", "s"],
  ["has", "s"],
  ["us", "s"],
  ["will", "ll"],
  ["have", "ve"],
  ["would", "d"],
  ["had", "d"],
  ["not", "nt"],
]);
/** The words that two are written as when they are run together. */
const FUSED = new Map([
  ["cant", "can not"],
  ["wont", "will not"],
  ["gonna", "going to"],
  ["wanna", "want to"],
  ["gotta", "got to"],
]);
/** Whether word `at` of `list` and the one before it are `short` written as one:
 * "I am" for "I'm", "going to" for "gonna". */
const isShortFor = (list: Word[], at: number, short: Word): boolean => {
  const [one, other] = [list[at - 1]?.key, list[at]?.key];
  if (!one || !other) return false;
  const end = SHORT.get(other);
  return (
    (end !== undefined && short.key === one + end) ||
    FUSED.get(short.key) === `${one} ${other}`
  );
};

/** Whether one of `said` is `key` with another word written on to it: "it's" or
 * "can't". */
const canBeShort = (key: string, said: Set<string>): boolean =>
  // "A" and "all" of "N B A all season" are two words.
  (key === "i" || !/^\p{L}$/u.test(key)) &&
  (said.has(`${key}not`) ||
    [...SHORT.values()].some((end) => said.has(key + end)) ||
    [...FUSED].some(([one, two]) => said.has(one) && two === `${key} not`));

/** Whether `key` is among the `count` words of `list` from `at` on: still there
 * after a number, it is no part of it. */
const isNext = (list: Word[], at: number, count: number, key: string) =>
  list.slice(at, at + count).some((word) => word.key === key);

/** "am" or "pm" by itself. */
const isHalf = (word: Word | undefined) => /^[ap]m$/.test(word?.key ?? "");
/** Whether `list` ends in one that is a time's, not the "am" of "I am". */
const endsInHalf = (list: Word[]): boolean => {
  const before = list[list.length - 2]?.key ?? "";
  const isNumber = /^\p{N}/u.test(before) || NUMERALS.has(before);
  return isHalf(list[list.length - 1]) && (isNumber || before === "oclock");
};

/** "Thousand" as the languages with a "k" for it say it. */
const THOUSAND_WORD =
  /^(?:k|grand|thousands?|tausend|duizend|tusen|tusind|mil|mill|mille|mila|mii|mie|tuhat|tuhatta|ezer|bin|tis\u00edc\p{L}*|tysi\p{L}*|\u0442\u044b\u0441\u044f\u0447\p{L}*|\u0442\u0438\u0441\u044f\u0447\p{L}*|\u0445\u0438\u043b\u044f\u0434\p{L}*)$/u;

/** Units that are written with a letter they don't start with, or that "k"
 * stands for: "5 kilometers" is "5K", "5 pounds" is "5lb". */
const UNIT_LETTERS: Record<string, RegExp> = {
  k: /^(?:km|kil|quil|chil|\u043a\u043c|\u043a\u0456\u043b|\u043a\u0438\u043b)/u,
  l: /^pound/u,
  x: /^times/u,
};

/** How the words for money and "pounds" are written short after a number. */
const UNIT_SHORT: [RegExp, RegExp][] = [
  [/^pounds?$/u, /^(?:lbs?|gbp)$/u],
  [/^dollars?$/u, /^usd$/u],
  [/^euros?$/u, /^eur$/u],
  [/^cents?$/u, /^cts?$/u],
];
/** Whether `now` is the unit `then` written short: "lb" for "pounds". */
const isUnitShort = (then: string, now: string): boolean =>
  UNIT_SHORT.some(([full, short]) => full.test(then) && short.test(now));

/** The speeds that are said in more words than they are written in. */
const SPEEDS: [RegExp, RegExp][] = [
  [/^miles? per(?: hour)?$/u, /^mph$/u],
  [/^kilomet(?:er|re)s? per(?: hour)?$/u, /^(?:km h|kmh|kph)$/u],
];
const ENDS_SPEED = /^(?:per|hour|mph|h|kmh|kph)$/u;
/** How many words the same speed has where word `i` of `base` and word `j` of
 * `text` end it: 3 and 1 for "miles per hour" and "mph". */
const speedsAt = (
  base: Word[],
  i: number,
  text: Word[],
  j: number,
): [number, number][] => {
  const [was, is] = [base[i].key, text[j].key];
  if (was === is || !ENDS_SPEED.test(was) || !ENDS_SPEED.test(is)) return [];
  const ends = (list: Word[], at: number, count: number) =>
    list
      .slice(at + 1 - count, at + 1)
      .map(({ key }) => key)
      .join(" ");
  const counts: [number, number][] = [1, 2].flatMap((n) => [
    [3, n],
    [2, n],
    [n, 3],
  ]);
  // Only as many words as there are.
  const fits = counts.filter(([a, b]) => a <= i + 1 && b <= j + 1);
  return fits.filter(([a, b]) =>
    SPEEDS.some(([said, short]) => {
      const [x, y] = [ends(base, i, a), ends(text, j, b)];
      return (said.test(x) && short.test(y)) || (said.test(y) && short.test(x));
    }),
  );
};

/** Whether `letters` written on to a number are the word `unit`: "k" for
 * "thousand". */
const isUnitOf = (unit: Word, letters: string): boolean =>
  letters === "k"
    ? THOUSAND_WORD.test(unit.key) || UNIT_LETTERS.k.test(unit.key)
    : unit.key.startsWith(letters[0]) ||
      !!UNIT_LETTERS[letters[0]]?.test(unit.key);

/** Whether `heard` is what there was of `whole` before all of it was said:
 * "mil", "miles" or "m" of "million". */
const soundsBegun = (heard: string, whole: string): boolean =>
  heard.length === 1
    ? whole.startsWith(heard)
    : heard.length > 2 && whole.startsWith(heard.slice(0, 3));

/** How many words apart `word` is from the number `old` and the unit said after
 * it, when it is both of them: "20%" for "20 percent", "5km" for "5 kilometers",
 * "17:00" for "5 pm". */
const withUnit = (old: Word, unit: Word, word: Word): number | undefined => {
  const number = NUMERALS.get(old.key) ?? old.key;
  if (!/^\p{N}+$/u.test(number) || !hasNoDigit(unit)) return undefined;
  if (!/^\p{N}/u.test(word.key)) return undefined;
  if (isHalf(unit)) return 1;
  // "Miles" was the start of "million".
  if (word.scale && soundsBegun(unit.key, word.scale)) return 1;
  if (word.signed && !old.signed && /^\p{N}+$/u.test(word.key))
    return number === word.key ? 0 : 1;
  const rest = word.key.startsWith(number) ? word.key.slice(number.length) : "";
  // "5km", or "5.5km" once more was said.
  const letters = /^\p{N}*(\p{L}+)$/u.exec(rest)?.[1];
  if (letters)
    return isUnitOf(unit, letters) ? (rest === letters ? 0 : 1) : undefined;
  return /^(?:00)?(?:000)*$/.test(rest) && rest !== "" ? 1 : undefined;
};

/** Whether `is` can't be the last of `old` revised: any word but a time where
 * "pm" stood. */
const isOver = (old: Word[], is: Word | undefined): boolean =>
  endsInHalf(old) && !!is && !isHalf(is) && !/\p{N}/u.test(is.key);

/** The most words `likeness` compares. */
const LAST_WORDS = 8;

/** How many characters apart the last `changed` words of `old` are from the end
 * of `next`, when more of them are the same than not, else Infinity. It settles
 * which of two cuts as many words away it is: "web sight" became "website", not
 * "website opens". */
const likeness = (old: Word[], next: Word[], changed: number): number => {
  const [was, is] = [old[old.length - 1]?.key, next[next.length - 1]?.key];
  // A number in digits is like any other in its place: "5" went on as "5.50".
  // It is that place only when no word is missing: "24" isn't the "2024" before.
  if (changed === 1 && /^\p{N}/u.test(was ?? "") && /^\p{N}/u.test(is ?? ""))
    return next.length < old.length ? 2 : is.startsWith(was) ? 0 : 1;
  // The word before it, there still, is no other form of it: "cat" of "what cat".
  if (next.length < old.length && is !== was && is === old[old.length - 2]?.key)
    return Infinity;
  if (isOver(old, next[next.length - 1])) return Infinity;
  const chars = (list: Word[]) => [...list.map(({ key }) => key).join("")];
  const count = Math.min(changed, LAST_WORDS);
  if (count === 0) return Infinity;
  const last = chars(old.slice(-count));
  // Every word has a character, so no more words are needed.
  const end = chars(next.slice(-2 * last.length)).slice(-2 * last.length);
  let row = Array.from({ length: end.length + 1 }, () => 0);
  last.forEach((a, i) => {
    const following = [i + 1];
    end.forEach((b, j) => {
      following.push(
        Math.min(row[j] + (a === b ? 0 : 1), row[j + 1] + 1, following[j] + 1),
      );
    });
    row = following;
  });
  const apart = row[row.length - 1];
  return 2 * apart < last.length ? apart : Infinity;
};

/** The marks `text` ends in, without the signs of a number there. */
const MARKS_END = new RegExp(`(?:${SIGN}|[\\p{P}\\p{S}])*$`, "u");
const ANY_SIGN = new RegExp(SIGN, "gu");
const ending = (text: string) =>
  MARKS_END.exec(text.trimEnd())?.[0].replace(ANY_SIGN, "");

/**
 * The word-level edit distance between all of `baseWords` and the first j of
 * `textWords`, for every j. A word of a script written without spaces is several
 * of `words`: put down as one spaced word, or the other way around, it is one
 * revised word. So is a number in digits for the words it was said in, and "web
 * site" for "website" is none.
 */
const distances = (baseWords: Word[], textWords: Word[]): number[] => {
  const m = textWords.length;
  const saidInOf = textWords.map(mostSaidIn);
  const saidInBase = baseWords.map(mostSaidIn);
  const [baseIn, textIn] = [inNumbers(baseWords), inNumbers(textWords)];
  const ends = (within: number[], i: number) =>
    (within[i + 1] ?? 0) <= within[i];
  const lengths = (within: number) => Math.min(within, LONGEST_RUN - 1);
  const digitsIn = (list: Word[], within: number[], i: number) =>
    Array.from({ length: lengths(within[i]) }, (_, n) =>
      digitsOf(list, i - n, i + 1),
    );
  const textDigits = textWords.map((_, j) => digitsIn(textWords, textIn, j));
  const textNoDigit = textWords.map(hasNoDigit);
  // The newest row first; only those a run of characters can reach back to.
  const rows = [Array.from({ length: m + 1 }, (_, j) => j)];
  baseWords.forEach((old, i) => {
    const next = [i + 1];
    const baseDigits = digitsIn(baseWords, baseIn, i);
    const isShort = SHORT.has(old.key) || old.key === "to";
    for (let j = 1; j <= m; j++) {
      const word = textWords[j - 1];
      const cost = old.key === word.key ? 0 : 1;
      let least = Math.min(
        rows[0][j - 1] + cost,
        rows[0][j] + 1,
        next[j - 1] + 1,
      );
      if (word.run === 0) {
        for (let k = 2; k <= old.run; k++)
          least = Math.min(least, rows[k - 1][j - 1] + 1);
      } else if (old.run === 0 && !isHalf(old)) {
        for (let k = 2; k <= word.taken; k++)
          least = Math.min(least, rows[0][j - k] + 1);
      }
      if (word.run === 0 && old.run === 0) {
        // "5k today" for "5 today": the unit isn't still there after it.
        const both =
          i > 0 && textWords[j]?.key !== old.key
            ? withUnit(baseWords[i - 1], old, word)
            : undefined;
        if (both !== undefined) least = Math.min(least, rows[1][j - 1] + both);
        // One number is the same however it is written, and another one where all
        // of it was revised.
        baseDigits.forEach((digits, k) =>
          textDigits[j - 1].forEach((said, n) => {
            if (digits === "" || digits !== said) return;
            // The "dollars" after "25" are new where "twenty five" had none.
            const isNew = isPartOnly(word.key) && !hasPart(baseWords, i - k, i);
            if (!isNew) least = Math.min(least, rows[k][j - 1 - n]);
          }),
        );
        if (
          baseIn[i] &&
          textIn[j - 1] &&
          ends(baseIn, i) &&
          ends(textIn, j - 1)
        ) {
          const [k, n] = [lengths(baseIn[i]), lengths(textIn[j - 1])];
          least = Math.min(least, rows[k - 1][j - n] + 1);
        }
        for (const [a, b] of speedsAt(baseWords, i, textWords, j - 1))
          least = Math.min(least, rows[a - 1][j - b]);
        if (isShort && isShortFor(baseWords, i, word))
          least = Math.min(least, rows[1][j - 1]);
        if (j > 1 && isShortFor(textWords, j - 1, old))
          least = Math.min(least, rows[0][j - 2]);
        const saidIn = saidInOf[j - 1];
        const most = Math.min(Math.max(MOST_JOINED, saidIn), i + 1);
        for (let k = 2; k <= most; k++) {
          const from = i + 1 - k;
          if (k <= MOST_JOINED && spells(baseWords, from, i + 1, word.key))
            least = Math.min(least, rows[k - 1][j - 1]);
          else if (
            k <= saidIn &&
            !isNext(textWords, j, k, old.key) &&
            baseWords.slice(from, i + 1).every(hasNoDigit)
          )
            least = Math.min(least, rows[k - 1][j - 1] + 1);
        }
        // And the other way around, with more after it to tell where it ends.
        const mostIn = i + 1 < baseWords.length ? saidInBase[i] : 0;
        for (let k = 2; k <= Math.min(mostIn, j); k++)
          if (
            !isNext(baseWords, i + 1, k, word.key) &&
            textNoDigit.slice(j - k, j).every(Boolean)
          )
            least = Math.min(least, rows[0][j - k] + 1);
        for (let k = 2; k <= Math.min(MOST_PARTS, i + 1); k++)
          if (arePartsOf(baseWords, i + 1 - k, i + 1, word))
            least = Math.min(least, rows[k - 1][j - 1] + 1);
        for (let k = 2; k <= Math.min(MOST_JOINED, j); k++)
          if (spells(textWords, j - k, j, old.key))
            least = Math.min(least, rows[0][j - k]);
      }
      next[j] = least;
    }
    rows.unshift(next);
    rows.length = Math.min(rows.length, LONGEST_RUN);
  });
  return rows[0];
};

/** The most words after a cut that are compared to find it. */
const AHEAD = 6;

/** For each of `row`, how far the words after it are from `rest`. */
const distancesAhead = (row: number[], textWords: Word[], rest: string) => {
  const words = cutWords(folded(rest)).slice(0, AHEAD);
  const least = row.reduce((a, b) => Math.min(a, b));
  return row.map((distance, j) => {
    if (words.length === 0) return 0;
    if (distance > least + words.length) return Infinity;
    const next = textWords.slice(j, j + 2 * AHEAD + LONGEST_RUN);
    return distances(words, next).reduce((a, b) => Math.min(a, b));
  });
};

/** What is said while thinking, and gone when the text is done. */
const IS_FILLER =
  /^[.,!?\u2026]*\s+(?:u+h*m+|u+h+|e+hm*|a+hm?|h+m+|m{3,}|\u00e4+h+m*|euh+|\u0445\u043c+|\u043c{3,})[.,\u2026]*\s*$/iu;
/** An opening quote before a word. */
const OPENS_QUOTE = /(?:^|\s)["'\u2018\u201c\u201e\u00ab]$/u;
/** A closing quote after a word. */
const ENDS_QUOTE = /^["'\u2019\u201c\u201d\u00bb]/u;
/** The names of a quote, as spoken_marks.rs has them. */
const QUOTE_NAME = /^(?:open |begin )?quote$/u;
const END_QUOTE_NAME = /^(?:unquote|(?:end|close) quote)$/u;
/** Spoken names for punctuation that can follow a word (spoken_marks.rs). */
const MARK_NAMES = new Map([
  [",", ["comma"]],
  [":", ["colon"]],
  [";", ["semicolon"]],
  ["?", ["question mark"]],
  ["!", ["exclamation mark", "exclamation point"]],
  ["\u2026", ["dot dot dot", "ellipsis"]],
  [".", ["period", "full stop"]],
]);
/** The names of the symbols that stand between spaces. */
const SYMBOL_NAMES = new Map([
  ["&", ["ampersand", "ampas and"]],
  ["*", ["asterisk", "asterix"]],
  ["+", ["plus sign"]],
  ["-", ["dash", "hyphen", "minus sign"]],
  ["=", ["equals sign", "equal sign", "equal to", "is equal to"]],
  [">", ["greater than sign", "greater than", "is greater than"]],
  ["<", ["less than sign", "less than", "is less than"]],
  ["|", ["vertical bar"]],
  ["/", ["slash", "forward slash"]],
  ["@", ["at sign", "at symbol"]],
]);
/** Whether `name` is what the symbol `marks` ends in is called. */
const isNameOf = (name: Word[], marks: string): boolean => {
  const mark = marks
    .trim()
    .slice(-1)
    .replace(/[\u2013\u2014]/u, "-");
  const said = name.map(({ key }) => key).join(" ");
  const names = SYMBOL_NAMES.get(mark);
  if (names) return names.includes(said);
  // One of the person's own marks: "\u2665" for "fancy heart". The sign of an
  // amount stands where it wants: "20 \u20ac at the" for "\u20ac20 at the".
  return (
    /^(?!\p{Sc})\p{S}$/u.test(mark) && !name.some(({ key }) => isOfNumber(key))
  );
};
/** `base` without the words that are marks in `text` by now ("quote" and
 * "unquote", "greater than sign"), and whether it ends in the name of a quote. */
const withoutNames = (
  base: Word[],
  said: Word[],
  text: string,
): { words: Word[]; endsInQuote: boolean } => {
  const gone = new Set<number>();
  // All that stands between two words, also what is written on to the second.
  const marks = [...said.map(({ start }) => start), text.length].map(
    (start) => {
      const end =
        start + /^[\p{P}\p{S}\s]*/u.exec(text.slice(start))![0].length;
      return /[\p{P}\p{S}\s]*$/u.exec(text.slice(0, end))![0];
    },
  );
  let endsInQuote = false;
  /** Where in `base` the name of the mark before word `j` is. */
  const between = (j: number, isQuote: boolean): [number, number] => {
    for (let i = -1; i < base.length; i++)
      for (let count = 1; count <= MOST_IN_NAME; count++) {
        const name = base.slice(i + 1, i + 1 + count);
        if (
          base[i]?.key === said[j - 1]?.key &&
          base[i + 1 + count]?.key === said[j].key &&
          (isQuote
            ? QUOTE_NAME.test(name.map(({ key }) => key).join(" "))
            : isNameOf(name, marks[j]))
        )
          return [i + 1, count];
      }
    return [0, 0];
  };
  said.forEach((_, j) => {
    const isQuote = OPENS_QUOTE.test(marks[j]);
    if (!isQuote && !/^\s+[\p{P}\p{S}]\s+$/u.test(marks[j])) return;
    const [from, count] = between(j, isQuote);
    for (let i = from; i < from + count; i++) gone.add(i);
    if (!isQuote || count === 0) return;
    const end = marks.findIndex((mark, k) => k > j && ENDS_QUOTE.test(mark));
    if (end < 0) return;
    const last = said[end - 1].key;
    const at = base.findIndex(
      ({ key }, i) => i >= from + count && key === last,
    );
    if (at < 0) return;
    const isEnd = (n: number) =>
      END_QUOTE_NAME.test(
        base
          .slice(at + 1, at + 1 + n)
          .map(({ key }) => key)
          .join(" "),
      );
    const names = [1, 2].find(isEnd) ?? 0;
    for (let i = at + 1; i <= at + names; i++) gone.add(i);
    endsInQuote = names > 0 && at + names === base.length - 1;
  });
  return { words: base.filter((_, i) => !gone.has(i)), endsInQuote };
};

/**
 * Offset in `text` where the speech beyond `base` begins: the start of word j,
 * where j has the least of `distances` (on a tie the one it is most like, then
 * one that ends in the same marks, then the larger j). `rest` is what `base` went
 * on with, where it is only the beginning of a text: that comes next.
 */
export function tailStart(base: string, text: string, rest = ""): number {
  const allText = cutWords(folded(text));
  const allBase = withoutNames(cutWords(folded(base)), allText, text).words;
  // A long text mostly begins as it did: only what comes after is compared.
  const changed = allBase.findIndex(({ key }, i) => key !== allText[i]?.key);
  const same = changed < 0 ? allBase.length : changed;
  const alike = Math.max(0, same - 2 * LONGEST_RUN);
  const [baseWords, textWords] = [allBase.slice(alike), allText.slice(alike)];
  const row = distances(baseWords, textWords);
  const ahead = distancesAhead(row, textWords, rest);
  const least = Math.min(...row.map((distance, j) => distance + ahead[j]));
  const isNumeral = (word: Word | undefined) => /^\p{N}/u.test(word?.key ?? "");
  const endsInNumber = isNumeral(baseWords[baseWords.length - 1]);
  let best = {
    j: 0,
    kept: 0,
    next: Infinity,
    leaves: true,
    apart: Infinity,
    off: 3,
    marks: true,
  };
  row.forEach((distance, j) => {
    const next = ahead[j];
    if (distance + next !== least) return;
    // All that was said on one side of the cut is there still: a word on the
    // other side is a new one.
    const kept = next === 0 ? 2 : distance === 0 ? 1 : 0;
    const apart = likeness(baseWords, textWords.slice(0, j), distance);
    const until = text.slice(0, textWords[j]?.start ?? text.length);
    const inRun = !!textWords[j - 1]?.run;
    const marks = !inRun && ending(until) !== ending(base);
    const off = placeOf(baseWords, textWords.slice(0, j), distance);
    // The number the text ended in is the one there now, not new speech.
    const leaves =
      endsInNumber && !isNumeral(textWords[j - 1]) && isNumeral(textWords[j]);
    const isCloser =
      kept !== best.kept
        ? kept > best.kept
        : next !== best.next
          ? next < best.next
          : leaves !== best.leaves
            ? !leaves
            : apart !== best.apart
              ? apart < best.apart
              : off !== best.off
                ? off < best.off
                : marks <= best.marks;
    if (isCloser) best = { j, kept, next, leaves, apart, off, marks };
  });
  // "5pm" is "5:30 pm" now, or "5" is: the half of the day is the number's. So
  // is the unit that was written on to it: "5km" is "5.5 km".
  const last = baseWords[baseWords.length - 1]?.key ?? "";
  const unit = textWords[best.j];
  const isUnit =
    /^\p{N}+$/u.test(textWords[best.j - 1]?.key ?? "") &&
    (isUnitShort(last, unit?.key ?? "") ||
      (/^(?:\p{N}+(?:[ap]m)?|[ap]m)$/u.test(last) && isHalf(unit)) ||
      (unit !== undefined && UNIT_ON.exec(last)?.[1] === unit.key));
  // "Salt &" is "salt and" now: the word is not new.
  const isWord =
    STANDS_APART.test(base) &&
    isSymbolOf(unit?.key ?? "", afterWords(base)) &&
    best.j > 0;
  return textWords[best.j + (isUnit || isWord ? 1 : 0)]?.start ?? text.length;
}

/** The letters written on to a number, as in the key of "5km". */
const UNIT_ON = /^\p{N}+(\p{L}+)$/u;

/** `text` with the unit it ends in written on to its number where the one `then`
 * has is: "5.5km" for "5.5 km", after "5km" (mirrors `with_unit_on` in
 * overlay_edit.rs). */
const withUnitOn = (text: string, then: string | undefined): string => {
  const unit = /\p{N}(\p{L}+)$/u.exec(then ?? "")?.[1];
  if (!unit || HALF.test(unit)) return text;
  const end = text.trimEnd().replace(PLAIN_END, "");
  const number = end.slice(0, -unit.length);
  const isIt = end.slice(-unit.length).toLowerCase() === unit.toLowerCase();
  return isIt && /\p{N}\s+$/u.test(number)
    ? number.trimEnd() + unit + text.slice(end.length)
    : text;
};

/** How unlikely the last of `now` is to be the last of `old` revised, for as many
 * words away: another word in its place is, "right" for "write". A script
 * written without spaces has no such places. A word that a mark stands before
 * now is new speech where none did, and so is any but a time where "pm"
 * stood. */
const placeOf = (old: Word[], now: Word[], distance: number): number => {
  const [was, is] = [old[old.length - 1], now[now.length - 1]];
  // "20 degrees" is still there before it is "20°".
  if (distance === 0)
    return now.length === old.length || was?.key === is?.key ? 0 : 1;
  if (isOver(old, is)) return 2;
  if (is?.run) return 0;
  if (was && is && was.key !== is.key) {
    if (is.begins && !was.begins) return 2;
  }
  return now.length === old.length ? 0 : 1;
};

/** What stands after the last word of `text`, a dash after a space included. */
const AFTER_WORDS = new RegExp(`(?:${SIGN}|[\\p{P}\\p{S}\\s])*$`, "u");
const afterWords = (text: string) => {
  const marks = AFTER_WORDS.exec(text.trimEnd())?.[0] ?? "";
  // The last point of "5 p.m." is not among them.
  const said = text.slice(0, text.trimEnd().length - marks.length);
  return DOTTED_END.test(said) ? marks.replace(/^\./, "") : marks;
};

const PAIRS: Record<string, string> = {
  ")": "(",
  "]": "[",
  "}": "{",
  "\u00bb": "\u00ab",
  "\u201d": "\u201c",
  "\u300b": "\u300a",
  "\u300d": "\u300c",
  "\u300f": "\u300e",
  "\u3011": "\u3010",
  "\uff09": "\uff08",
};

// A mark that says something by itself, as "$" and "%" do, and one that doesn't
// (mirrors `is_symbol` in overlay_edit.rs).
const SYMBOL = `[${CURRENCIES}${UNIT_SIGNS}+#@&=/*_]`;
const CURRENCY = `[${CURRENCIES}]`;
const CLOSES_NUMBER = new RegExp(`^\\s*${SIGN}`, "u");
const ENDS_IN_CURRENCY = new RegExp(`${CURRENCY}\\s*$`, "u");
// A letter of a word before it. A script written without spaces has none.
const SPACED_LETTER = `(?!${UNSPACED})[\\p{L}\\p{M}]`;
const SIGN_BEFORE = new RegExp(
  `[-−]?(?:(?<!${SPACED_LETTER}|\\p{N})${COUNTRY})?${CURRENCY}[^\\S\\n]+$`,
  "u",
);
const NOT_ITS_SIGN = new RegExp(
  `(?:${SPACED_LETTER}|${CURRENCY}|\\p{N}\\s*)$`,
  "u",
);
const SIGN_AROUND = new RegExp(
  `^(?:${COUNTRY}?${SIGN}|\\s)+|(?:${SIGN}|\\s)+$`,
  "gu",
);
const PLAIN_MARK = `(?:(?!${SYMBOL})[\\p{P}\\p{S}])`;
const HAS_SYMBOL = new RegExp(SYMBOL, "u");
/** A symbol after a space at the end of a text: "bread & " and "red | ". */
const STANDS_APART =
  /[^\s\p{P}\p{S}]\s+(?![.,!?;:\u2026"'\u2018-\u201f])[\p{P}\p{S}]\s*$/u;
const HAS_APART = /\s[\p{P}\p{S}][.,!?;:\u2026]*(?:\s|$)/u;
const PLAIN_START = new RegExp(`^${PLAIN_MARK}+`, "u");
const PLAIN_END = new RegExp(`(?:${PLAIN_MARK}|\\s)+$`, "u");
// "5 +", a number with the start of what it is added to.
const OPERATOR_END = new RegExp(
  `(?:\\s+(?:(?!${SIGN})[\\p{P}\\p{S}])+)+\\s*$`,
  "u",
);
const ONE_MINUS = /^[^-−]*[-−]$/u;
const STARTS_NUMBER = new RegExp(
  `^(?:\\p{N}|${SYMBOL}|${COUNTRY}${CURRENCY})`,
  "u",
);

/** Whether `text` ends in `marks` already. The symbol of a longer run of it is
 * another one: "C++" does not end in the plus of "C++ + 5". */
const endsIn = (text: string, marks: string): boolean =>
  text.endsWith(marks) &&
  !(HAS_SYMBOL.test(marks) && text.endsWith([...marks][0] + marks));

/** `marks` without those that `head` ends in already: all of them, or the start
 * of them, since the number it ends in may have brought its symbol ("20%", or
 * "20%." before a mark of the edit). */
export function marksLeft(head: string, marks: string): string {
  return unfolded(leftOf(folded(head), folded(marks)));
}

const leftOf = (head: string, marks: string): string => {
  if (endsIn(head, marks)) return "";
  const number = head.replace(PLAIN_END, "");
  for (let end = marks.length; end > 0; end--) {
    const start = marks.slice(0, end);
    if (!HAS_SYMBOL.test(start)) continue;
    const sign = start.trimStart();
    if (endsIn(head, sign) || endsIn(number, sign)) return marks.slice(end);
  }
  // An amount that has a sign takes no second one: "€ 500" for "500 €", and
  // "21€" where "20%" was heard.
  return HAS_SIGN.test(lastNumber(head) ?? "")
    ? marks.replace(CLOSES_NUMBER, "")
    : marks;
};

/** Whether `head` has a single quote that `mark` would close. One between two
 * letters is an apostrophe (mirrors `has_open_single` in overlay_edit.rs). */
const hasOpenSingle = (head: string, mark: string): boolean => {
  const quotes =
    mark === "'"
      ? /(?<=^|[\s([{\u00ab\u201c\u201e"])(')|'(?![\p{L}\p{N}])/gu
      : /(\u2018)|\u2019(?![\p{L}\p{N}])/gu;
  let open = 0;
  for (const [, opener] of head.matchAll(quotes))
    open = opener ? open + 1 : Math.max(0, open - 1);
  return open > 0;
};

/** Whether this mark closes an open pair, or undefined for other marks. */
const closesPair = (head: string, mark: string) => {
  const count = (c: string) => head.split(c).length - 1;
  if (mark === '"') return count(mark) % 2 === 1;
  if (mark === "'" || mark === "\u2019") return hasOpenSingle(head, mark);
  const opener = PAIRS[mark];
  return opener === undefined ? undefined : count(opener) > count(mark);
};

/** Those of `said` that the text of the edit lacks. One that closes a pair
 * needs one that the edit opened (mirrors `marks_for` in overlay_edit.rs). */
export function marksFor(edited: string, said: string): string {
  const head = edited.trimEnd();
  const marks = marksLeft(head, said);
  // Text that was all deleted leaves no word for them to stand after.
  if (head === "" || endsIn(head, marks)) return "";
  return [...marks].filter((mark) => closesPair(head, mark) !== false).join("");
}

/** Where the currency sign with a space after it starts that the amount at `at`
 * has before it ("€ 500"), its minus included, or `at` (mirrors `sign_before`
 * in overlay_edit.rs). */
const signBefore = (text: string, at: number): number => {
  if (!/^[-−.,]*\p{N}/u.test(text.slice(at))) return at;
  const start = text.slice(0, at).search(SIGN_BEFORE);
  // "US$ 500", and "500 € 20 times", where it is the first one's.
  return start < 0 || NOT_ITS_SIGN.test(text.slice(0, start)) ? at : start;
};

/** The last `count` words of `text`, with a symbol on either side ("$20",
 * "20%", "€ 20") and the minus or the leading point of a number (".5", ",5"),
 * but without the other marks around them, and where they start. */
const lastWords = (
  text: string,
  count: number,
): { said: string; at: number } | null => {
  const all = words(text);
  const first = all[all.length - count];
  if (!first) return null;
  const from = text.slice(first.start);
  const marks = from.match(PLAIN_START)?.[0] ?? "";
  const bare = from.slice(marks.length);
  const last = marks[marks.length - 1];
  const point =
    /^[.,]$/.test(last ?? "") &&
    marks.indexOf(last) === marks.length - 1 &&
    /^\d/.test(bare)
      ? 1
      : 0;
  const minus =
    ONE_MINUS.test(marks.slice(0, marks.length - point)) &&
    STARTS_NUMBER.test(bare);
  const at = signBefore(
    text,
    first.start + marks.length - point - (minus ? 1 : 0),
  );
  const said = text.slice(at).replace(OPERATOR_END, "");
  const bareEnd = said.replace(PLAIN_END, "");
  const isDotted = DOTTED_END.test(bareEnd) && said[bareEnd.length] === ".";
  return { said: isDotted ? `${bareEnd}.` : bareEnd, at };
};

/** How many words the number `text` ends in is written as: two for "3:30 PM"
 * and for "12 500", 0 when it ends in no number. */
const numberWords = (text: string): number => {
  const all = words(text);
  const half = /^[ap]m$/.test(all[all.length - 1]?.key ?? "") ? 1 : 0;
  if (!/^\p{N}/u.test(all[all.length - 1 - half]?.key ?? "")) return 0;
  if (half) return 2;
  let count = 1;
  let at = all[all.length - 1].start;
  // Three digits after a space can be the thousands' next group.
  while (/^\d{3}(?!\d)/.test(text.slice(at)) && count < all.length) {
    const { start } = all[all.length - 1 - count];
    if (!/^[\p{P}\p{S}]*\d{1,3}\s$/u.test(text.slice(start, at))) break;
    count += 1;
    at = start;
  }
  return count;
};

/** The number `text` ends in, what was written on to it included ("3pm",
 * "3:30 PM"). */
const lastNumber = (text: string): string | undefined => {
  const count = numberWords(text);
  return count ? lastWords(text, count)?.said : undefined;
};

/** The words `base` ends in that `before`, the same speech, has in digits: as
 * few as the word before them allows. */
const saidAs = (base: string, before: string): string | undefined => {
  const old = words(base);
  const now = words(before);
  const wanted = now[now.length - 1 - numberWords(before)]?.key;
  for (let count = 1; count < Math.min(old.length + 1, LONGEST_RUN); count++) {
    if (!hasNoDigit(old[old.length - count])) return undefined;
    if (old[old.length - count - 1]?.key === wanted)
      return lastWords(base, count)?.said;
  }
  return undefined;
};

/** The words `base` ends in that are the number `before` ends in, put down in
 * parts: "2 million 300" for "2,300,000". */
const inParts = (base: string, before: string): string | undefined => {
  const old = words(base);
  const now = words(before);
  const number = now[now.length - numberWords(before)];
  if (!number) return undefined;
  for (let count = Math.min(MOST_PARTS, old.length); count > 1; count--)
    if (arePartsOf(old, old.length - count, old.length, number)) {
      const said = lastWords(base, count)?.said;
      // "3:30 PM" and "12 500" are one number already, and so is "20%".
      const isPut =
        /\p{N}/u.test(said ?? "") && numberWords(said ?? "") < count;
      return isPut ? said : undefined;
    }
  return undefined;
};

/** The number and the unit said after it that `base` ends in, where more was
 * said on to them and `before` has both in one: "5 dollars" is "$5.25" now, and
 * "5 miles" is "5.5mi". */
const grownUnit = (base: string, before: string): string | undefined => {
  const [number, unit] = words(base).slice(-2);
  const now = words(before);
  const word = now[now.length - 1];
  if (!unit || !word || isHalf(unit)) return undefined;
  if (/^\p{N}*/u.exec(word.key)?.[0] === number.key) return undefined;
  return word.key.startsWith(number.key) &&
    withUnit(number, unit, word) !== undefined
    ? lastWords(base, 2)?.said
    : undefined;
};

/** The number in "$500", "-$500", "500 €" or "20%". */
const withoutSign = (number: string): string => {
  const minus = /^[-−]*/u.exec(number)?.[0] ?? "";
  return minus + number.slice(minus.length).replace(SIGN_AROUND, "");
};

/** A number as its parts: "-$20.5k", "3:30 PM", "20 %OFF". */
type NumberParts = {
  minus: string;
  before: string;
  amount: string;
  letters: string;
  after: string;
  attached: string;
};
const NUMBER_START = new RegExp(`^(?:${COUNTRY}?${SIGN}|[-−\\s])*`, "u");
// One in words has no digit: all of it up to a sign.
const AMOUNT = new RegExp(
  `^(?:(?:(?!${SIGN})[^\\p{L}])*\\p{N}|(?:(?!\\s*${SIGN}).)*)`,
  "u",
);
const NUMBER_REST = new RegExp(`^(.*?)((?:\\s*${SIGN})+|$)(.*)$`, "su");

const partsOf = (number: string): NumberParts => {
  const start = NUMBER_START.exec(number)?.[0] ?? "";
  const bare = number.slice(start.length);
  const amount = AMOUNT.exec(bare)?.[0] ?? "";
  const [, spelled = "", after = "", rest = ""] =
    NUMBER_REST.exec(bare.slice(amount.length)) ?? [];
  // "6% PM" has its "PM" as "6 PM" does.
  const isApart = spelled === "" && HALF.test(rest);
  const [letters, attached] = isApart ? [rest, ""] : [spelled, rest];
  return {
    minus: start.replace(/[^-−]/gu, ""),
    before: start.replace(/[-−]/gu, ""),
    amount,
    letters,
    after,
    attached,
  };
};

const DIGITS = /^\p{N}[\p{N}\s]*$/u;
const PART = /[.,:/\u066b-]/u;
const HALF = /^\s*[ap]\.?m\.?$/iu;
const ORDINAL = /^(?:st|nd|rd|th|\u00aa|\u00ba)$/iu;
const THOUSAND = /^[\s\ufdd2]*k$/iu;
/** The "pm" that `text` ends in. */
const halfOf = (text: string): string | undefined =>
  /(?:^|[\p{N}\s])([ap]\.?m\.?)$/iu.exec(text)?.[1];

/** `amount` without the marks between its thousands: "5000.50" for
 * "5,000.50". */
const plain = (amount: string) =>
  amount.replace(/[,\s'\u2019](?=\p{N}{3}(?!\p{N}))/gu, "");

/** What `amount` has after `start`, the same digits however either marks its
 * thousands, or undefined where they are others. */
const after = (start: string, amount: string): string | undefined => {
  const wanted = plain(start);
  for (let end = 1; end <= amount.length; end++)
    if (plain(amount.slice(0, end)) === wanted) return amount.slice(end);
  return undefined;
};

/** What was said on to `then` in `now`: ".5", ":30", ",000", or the zeros of
 * "hundred" and "thousand". "20" is not the start of "205" or "2000". */
const saidOn = (then: string, now: string): string | undefined => {
  const rest = after(then, now);
  if (!rest || PART.test(rest[0]) || /^\s/u.test(rest)) return rest;
  const { length } = /^\p{N}*/u.exec(rest)?.[0] ?? "";
  const isHundred = /^00(?:000)*(?!\p{N})/u.test(rest) && !then.endsWith("0");
  return length % 3 === 0 || isHundred ? rest : undefined;
};

/** What the letters after an amount multiply it by, as a power of ten: 3 for
 * the "k" of "5k" and "5k PM". "5m" is five meters. */
const scaleOf = (letters: string): number => {
  const unit = letters.replace(/\s[ap]\.?m\.?$/iu, "").trim();
  const power =
    unit.startsWith(HELD) && POWERS.get(unit.slice(1).toLowerCase());
  if (typeof power === "number") return power;
  if (THOUSAND.test(unit)) return 3;
  return (
    { M: 6, mn: 6, B: 9, bn: 9, T: 12, tn: 12 }[unit.replace(HELD, "")] ?? 0
  );
};

/** Whether both multiply an amount by the same: "k" and "K", "M" and "mn". */
const isSameScale = (one: string, other: string): boolean =>
  scaleOf(one) > 0 &&
  scaleOf(one) === scaleOf(other) &&
  ![one, other].some((letters) => /\s/u.test(letters.trim()));

/** An amount as what it is worth, whole, and the part after that as written:
 * 6500 for "6.5k", 5 and ".50" for "5.50", 5 and ":30" for "5:30". Undefined
 * for one that isn't a plain number: "3/4", "six". */
type Worth = { whole: number; part: string };
const MOST_DIGITS = 15;
const worthOf = ({ amount, letters }: NumberParts): Worth | undefined => {
  const [, digits, part] =
    /^([0-9]+)((?:[.,\u066b][0-9]+)?|:[0-9:]+)$/.exec(plain(amount)) ?? [];
  if (digits === undefined) return undefined;
  const scale = scaleOf(letters);
  if (digits.length + scale > MOST_DIGITS) return undefined;
  if (scale === 0) return { whole: Number(digits), part };
  const tail = part.slice(1);
  if (part.startsWith(":") || tail.length > scale) return undefined;
  return { whole: Number(digits + tail.padEnd(scale, "0")), part: "" };
};

/** The cents or minutes of `part`, the same however they are written: none for
 * ".00", and ".5" is ".50". */
const centsOf = (part: string): string =>
  part.startsWith(":") ? part : part.slice(1).replace(/0+$/, "");

/** What an amount is worth `power` places up: 6500 for "6.5" and 3. Undefined
 * where part of it is left ("6.5" and 0). */
const raised = ({ whole, part }: Worth, power: number): number | undefined => {
  const tail = centsOf(part);
  return tail.length > power
    ? undefined
    : Number(whole + tail.padEnd(power, "0"));
};

/** The place of the last digit that says something: 100 for 1500, 1 for 25. */
const lastPlace = (whole: number): number => {
  let place = 1;
  while (whole > 0 && whole % (place * 10) === 0) place *= 10;
  return place;
};

/** How speech goes on with a number: "hundred", "thousand" and up, or a number
 * smaller than its last place ("twenty" and "five"), or both. */
const SAID_ON = [2, 3, 5, 6, 8, 9, 11, 12];

/** How `is` goes on from `was`: by which of `SAID_ON`, or 0, what more was
 * said, and whether its cents are still beside that. No number that ends in a
 * zero has hundreds: "20" and "2000" are two numbers. */
const saidOnBy = (
  was: Worth,
  is: Worth,
): { power: number; rest: number; hasCents?: boolean } | undefined => {
  const fits = (from: number | undefined, power: number) => {
    const rest = is.whole - (from ?? Infinity);
    return rest >= 0 && rest < lastPlace(from ?? 0) ? { power, rest } : null;
  };
  // A number with cents goes on no more: "20.50" isn't the start of "25".
  const isThere = centsOf(was.part) === centsOf(is.part);
  const isOver = !isThere && centsOf(was.part) !== "" && was.whole !== is.whole;
  const same = isOver ? null : fits(was.whole, 0);
  if (same || is.part.startsWith(":")) return same ?? undefined;
  for (const power of SAID_ON) {
    if (power % 3 !== 0 && was.whole % 10 === 0) continue;
    // Its cents are a part of what "thousand" makes of it, or are still there.
    const more = fits(raised(was, power) || undefined, power);
    if (more) return more;
    const start = isThere && was.whole > 0 ? was.whole : undefined;
    const still = start ? fits(start * 10 ** power, power) : null;
    if (still) return { ...still, hasCents: true };
  }
  return undefined;
};

const hasGroups = (amount: string) => /[0-9][,\s'\u2019][0-9]{3}/u.test(amount);

/** `whole` written as the amount `like` is: "6,500" for "5,500", "6.5" for the
 * "5.5" of "5.5k". One too short to have thousands leaves that to `mine`. */
const writtenLike = (
  whole: number,
  like: NumberParts,
  mine: NumberParts,
): string => {
  const scale = scaleOf(like.letters);
  if (scale > 0) {
    const digits = String(whole).padStart(scale + 1, "0");
    const tail = digits.slice(-scale).replace(/0+$/, "");
    const mark = /[.,\u066b]/u.exec(plain(like.amount))?.[0] ?? ".";
    return digits.slice(0, -scale) + (tail && mark + tail);
  }
  const isShort = !/[0-9]{4}/.test(plain(like.amount));
  const grouped = isShort ? mine.amount : like.amount;
  const mark = /[0-9]([,\s'\u2019])[0-9]{3}(?![0-9])/u.exec(grouped)?.[1];
  return mark
    ? String(whole).replace(/\B(?=(?:[0-9]{3})+$)/g, mark)
    : String(whole);
};

/** What the edit's amount is worth `power` places up, or undefined where it
 * stays as typed: "$6,000" and "$6k" typed over "$5" have the thousand already,
 * and "$50" and "$1,250" are amounts of their own. */
const ownRaised = (
  then: Worth,
  own: Worth,
  power: number,
): number | undefined => {
  const times = 10 ** power;
  const length = (whole: number) => String(whole).length;
  const cents = centsOf(then.part).length;
  const hasIt =
    own.whole % 10 ** Math.max(power - cents, 0) === 0 &&
    own.whole >= times &&
    length(Math.floor(own.whole / times)) === length(then.whole);
  if (hasIt) {
    // The cents both have are a part of what "thousand" makes of it: "6000.5"
    // for "5.5" is 6500 once that is 5500.
    const both =
      own.whole % times === 0 && centsOf(own.part) === centsOf(then.part)
        ? cents
        : 0;
    return (
      own.whole + (both ? Number(centsOf(own.part).padEnd(power, "0")) : 0)
    );
  }
  const [was, mine] = [String(then.whole), String(own.whole)];
  const isCompleted =
    mine.startsWith(was) && /^0+$/.test(mine.slice(was.length));
  const isOther = power % 3 === 2 && mine.length !== was.length;
  if (isCompleted || isOther || own.whole >= 1000) return undefined;
  return raised(own, power);
};

type Since = {
  amount: string;
  base: string;
  letters: string;
  /** Whether "thousand" was said of what was typed. */
  isRaised?: boolean;
};

/** The amount of the edit with what was said on to it since, the letters that
 * say what that is worth, and the amount the edit began from as it is now
 * (`base`). Undefined where it stays as typed: nothing was said on to it, the
 * speech has another amount now, or the two can't be told apart. */
const amountSince = (
  was: NumberParts,
  mine: NumberParts,
  is: NumberParts,
): Since | undefined => {
  const isScaled = scaleOf(mine.letters) > 0;
  const isRescaled = scaleOf(mine.letters) !== scaleOf(was.letters);
  if (
    plain(was.amount) === plain(is.amount) &&
    scaleOf(was.letters) === scaleOf(is.letters)
  )
    return undefined;
  const [then, own, now] = [worthOf(was), worthOf(mine), worthOf(is)];
  if (!then || !own || !now) {
    // Not plain numbers: only what was written on to it counts.
    const more = saidOn(was.amount, is.amount);
    const isPlain = DIGITS.test(was.amount) && DIGITS.test(mine.amount);
    return more !== undefined && isPlain && !isRescaled
      ? { amount: mine.amount + more, base: is.amount, letters: is.letters }
      : undefined;
  }
  const isTime = ({ part }: Worth) => part.startsWith(":");
  // A time is one still, and only the hour of it was typed.
  const isChanged = centsOf(own.part) !== centsOf(then.part);
  const isSameTime = isTime(now) && !isChanged;
  if ((isTime(then) || isTime(own)) && !isSameTime) return undefined;
  // And "6k" is none.
  if (isTime(now) && isScaled) return undefined;
  // Said as it was typed.
  if (own.whole === now.whole && own.part === now.part) return undefined;
  const said = saidOnBy(then, now);
  if (!said) {
    // It says what was typed, and more.
    const more = own.whole === 0 ? undefined : saidOnBy(own, now);
    if (
      more &&
      (more.power > 0 || ["", centsOf(now.part)].includes(centsOf(own.part)))
    )
      return { amount: is.amount, base: is.amount, letters: is.letters };
    // The "k" both had was taken back: "$20.5k" is "$20.5" again.
    const isUnscaled =
      isScaled && was.letters === mine.letters && scaleOf(is.letters) === 0;
    if (!isUnscaled) return undefined;
    const unscaled = (parts: NumberParts) => ({ ...parts, letters: "" });
    const start = worthOf(unscaled(was));
    const back = start && saidOnBy(start, now);
    if (!back || back.power > 2) return undefined;
    return (
      amountSince(unscaled(was), unscaled(mine), is) ?? {
        amount: mine.amount,
        base: was.amount,
        letters: is.letters,
      }
    );
  }
  const { power, rest, hasCents = false } = said;
  if (isScaled && isRescaled) {
    const [, typed = "", tail = ""] =
      /^([0-9]+)([.,\u066b][0-9]+)?$/.exec(mine.amount) ?? [];
    const isBegun = typed !== "" && centsOf(tail) === centsOf(then.part);
    // "point five" said of a typed "6k" makes that "6.5k", not 6000 and a half.
    if (now.whole === then.whole && then.whole < 1000) {
      const amount = typed + now.part.replace(/[^0-9]?0+$/, "");
      if (!isBegun || amount === mine.amount) return undefined;
      return { amount, base: is.amount, letters: mine.letters };
    }
    // And they are cents once the thousand is said: "$6,000.50".
    if (hasCents && isBegun && tail !== "") {
      const whole = Number(typed) * 10 ** scaleOf(mine.letters);
      const full = { ...mine, amount: `${whole}${tail}`, letters: "" };
      return (
        amountSince(was, full, is) ?? {
          amount: writtenLike(whole, is, mine) + now.part,
          base: is.amount,
          letters: is.letters,
        }
      );
    }
  }
  // "6pm" is no thousands, though "530 PM" goes on with it.
  if (HALF.test(mine.letters) && (power > 2 || scaleOf(is.letters) > 0))
    return undefined;
  // "30k" typed over "20" isn't 30,005 once "twenty five" was said.
  const isOther = power === 0 && own.whole >= 1000 && then.whole < 1000;
  const isSame = own.whole === now.whole || isOther;
  const bare = (worth: Worth) => (hasCents ? { ...worth, part: "" } : worth);
  const from =
    power === 0 ? own.whole : ownRaised(bare(then), bare(own), power);
  const fits = !isSame && from !== undefined && rest < lastPlace(from);
  // "6.5" typed over "5" has the hundreds of "five thousand five hundred".
  const isFull =
    !isSame && !fits && power > 0 && isChanged && centsOf(own.part) !== "";
  const whole = from === undefined || !(fits || isFull) ? own.whole : from;
  const isRaised = whole !== own.whole;
  // The cents or minutes are the edit's where it changed them.
  const isOwn = power > 0 ? centsOf(own.part) !== "" : isChanged;
  // "6.00" is still that where "5.00" is "5" now.
  const isAsWritten = now.part === "" && centsOf(own.part) === "";
  // A thousand that both have the cents of has taken them in: "5.5" is "5,500".
  const isAbsorbed =
    power > 0 && from !== undefined && centsOf(own.part) !== "" && !isChanged;
  const isKept =
    hasCents || isAbsorbed ? isChanged : !isRaised && (isOwn || isAsWritten);
  const part = isKept ? own.part : now.part;
  const total = fits ? whole + rest : whole;
  // Zeros for cents are the speech's: they say nothing of another amount.
  const isTyped =
    fits && power === 0
      ? part === own.part
      : centsOf(part) === centsOf(own.part);
  if (total === own.whole && isTyped) return undefined;
  const isInLetters = scaleOf(is.letters) > 0;
  // With cents it is written in full: "6,050.00", never "6.05.00k".
  const like = isInLetters && part !== "" ? mine : is;
  if (total !== own.whole || isScaled)
    return {
      amount: writtenLike(total, like, mine) + part,
      base: isFull
        ? writtenLike(now.whole - rest, is, was) + now.part
        : is.amount,
      letters: like.letters,
      isRaised,
    };
  // Written as the speech now has it where the edit had taken that over:
  // "$6000" for "$5000", which is "$5,000.50" now.
  const isTakenOver =
    hasGroups(mine.amount) === hasGroups(was.amount) &&
    was.amount !== is.amount.slice(0, was.amount.length) &&
    !isInLetters;
  const start = isTakenOver
    ? writtenLike(total, is, mine)
    : mine.amount.slice(0, mine.amount.length - own.part.length);
  return {
    amount: start + part,
    base: is.amount,
    letters: isInLetters ? mine.letters : is.letters,
  };
};

/** `is` with a time written as one where `was`, which the edit changed, is: "5:35"
 * for the "535" or "5.35" that "5:30" became. "$5.35" is none. */
const asTime = (was: NumberParts, is: NumberParts): NumberParts => {
  if (is.before !== "" || is.after !== "") return is;
  const then = /^([0-9]{1,2}):[0-9]{2}$/.exec(was.amount);
  const now = /^([0-9]{1,2})\.?([0-5][0-9])$/.exec(is.amount);
  const isOne = then && now && (then[1] === now[1] || HALF.test(is.letters));
  return isOne ? { ...is, amount: `${now[1]}:${now[2]}` } : is;
};

/** `own`, what the edit has where the speech had `then`, with what became of it
 * since: `now`. Each part stays as the edit changed it and is as said otherwise,
 * so the number has one sign. `base` is the number the edit began from as it is
 * now: as said, but as it was in each part the edit changed, so that part is
 * still the edit's (mirrors `number_since` in overlay_edit.rs). */
const numberSince = (
  then: string,
  own: string,
  now: string,
): { number: string; base: string } => {
  const [was, mine] = [partsOf(then), partsOf(own)];
  const said = partsOf(now);
  const is = mine.amount === was.amount ? said : asTime(was, said);
  const base = { ...is };
  const number = { ...is };
  const keep = (...names: (keyof NumberParts)[]) => {
    for (const name of names) {
      number[name] = mine[name];
      base[name] = was[name];
    }
  };
  if (mine.minus !== was.minus) keep("minus");
  if (mine.before !== was.before || mine.after !== was.after) {
    // "20°" is "20.5°C" once that was said.
    const scaled = mine.after.trim() === "\u00b0" && SCALE.test(is.after);
    keep("before");
    if (!scaled) keep("after");
  }
  if (mine.attached !== was.attached) keep("attached");
  // "5K" typed for "5k" is the same amount, written another way. "km" said
  // since is another unit, and the typed one stays.
  const isOtherUnit =
    is.amount === was.amount && /\S/u.test(is.letters) && !scaleOf(is.letters);
  const isRecased =
    mine.letters !== was.letters &&
    isSameScale(mine.letters, was.letters) &&
    !isOtherUnit;
  const lettered = mine.letters !== was.letters && !isRecased;
  const isRescaled = scaleOf(mine.letters) !== scaleOf(was.letters);
  const isAmount = mine.amount !== was.amount || isRescaled;
  const since = isAmount ? amountSince(was, mine, is) : undefined;
  if (since) [number.amount, base.amount] = [since.amount, since.base];
  else if (isAmount) keep("amount");
  if (isAmount || lettered || isRecased) {
    const isHeard = HALF.test(is.letters) && !HALF.test(was.letters);
    // The "pm" that is in the edit stays when the speech has none any more.
    const isGone = HALF.test(was.letters) && is.letters === "";
    // An amount as typed has the letters that say what it is worth.
    const isScale =
      isAmount && !since && scaleOf(is.letters) !== scaleOf(mine.letters);
    if (isHeard && !isTime(mine, is))
      // "6k AM radio stations": no time, so nothing takes its place.
      number.letters = lettered
        ? `${mine.letters} ${is.letters.trim()}`
        : is.letters;
    else if (
      (lettered && !(isRescaled && since)) ||
      isScale ||
      isHeard ||
      isGone
    )
      keep("letters");
    else {
      number.letters = since?.letters ?? is.letters;
      // "6K" typed for "5k" is written that way still.
      if (isSameScale(number.letters, mine.letters))
        number.letters = mine.letters;
      // A "k" the edit typed is the edit's still.
      if (isRescaled && !since?.isRaised && scaleOf(number.letters) > 0)
        base.letters = was.letters;
      // "21" for "20" is no "21th" once "20th" was said.
      if (ORDINAL.test(number.letters)) number.letters = "";
    }
  }
  return { number: asWritten(number), base: asWritten(base) };
};

/** Whether the edit has the time that `is` says "pm" of: "6am", "18:00", "18". */
const isTime = (mine: NumberParts, is: NumberParts) => {
  const hour = parseInt(mine.amount, 10);
  const isLate = mine.amount.includes(":") || /p/iu.test(is.letters);
  return HALF.test(mine.letters) || (isLate && hour > 12 && hour < 24);
};

const asWritten = (parts: NumberParts): string => {
  const { minus, before, amount, letters, after, attached } = parts;
  // A word after the sign, not in it: "6% AM".
  const isApart = after.trim() !== "" && HALF.test(letters);
  const rest = isApart ? `${after} ${letters.trim()}` : letters + after;
  return minus + before + amount + rest + attached;
};

type Place = { said: string; at: number; index: number; wordBefore?: string };

/** What the number `said` is worth, a sign aside: "2000000" for "2 million" and
 * "$2M", "5.5" for "5.50", "5" for "5:00". Undefined for one with a unit. */
const amountOf = (said: string): string | undefined => {
  if (!/[0-9]/.test(said)) return undefined;
  const parts = partsOf(said.replace(PLAIN_START, "").replace(PLAIN_END, ""));
  const half = HALF.test(parts.letters);
  const isPlain = half || parts.letters === "" || scaleOf(parts.letters) > 0;
  const worth = isPlain && !parts.attached ? worthOf(parts) : undefined;
  if (!worth) return undefined;
  const { whole, part } = worth;
  const rest = part.startsWith(":")
    ? part.replace(/(?::00)+$/, "")
    : centsOf(part);
  const point = rest === "" || rest.startsWith(":") ? "" : ".";
  const letters = half ? parts.letters.replace(/[^\p{L}]/gu, "") : "";
  return `${whole}${point}${rest}${letters.toLowerCase()}`;
};

/** Whether both are the same number, a sign aside: "2 million" is "2,000,000",
 * and "5.50" isn't "550". */
const isSameNumber = (one: string, other: string): boolean => {
  const amount = amountOf(one);
  return (
    withoutSign(one) === withoutSign(other) ||
    (amount !== undefined &&
      amount === amountOf(other) &&
      partsOf(one).minus === partsOf(other).minus)
  );
};

/** Every place `text` has the number `then`, whatever its sign, with how many
 * words are ahead of it and the last of them. "500" is in neither "1 500" nor "500 000", and "3" isn't in
 * "3 PM". One in words is found only at the end, since it can go on ("twenty
 * five"). */
const placesOf = (text: string, then: string): Place[] => {
  const all = words(text);
  const wanted = words(then);
  const count = wanted.length;
  const upTo = (k: number) => text.slice(0, all[k]?.start ?? text.length);
  const places: Place[] = [];
  const first = /\p{N}/u.test(then) ? count : Math.max(all.length, count);
  for (let k = first; k <= all.length; k++) {
    if (!wanted.every(({ amount }, i) => all[k - count + i].amount === amount))
      continue;
    if (numberWords(upTo(k)) > count) continue;
    if (k < all.length && numberWords(upTo(k + 1)) > count) continue;
    const last = lastWords(upTo(k), count);
    if (!last || !isSameNumber(last.said, then)) continue;
    places.push({
      ...last,
      index: k - count,
      wordBefore: all[k - count - 1]?.key,
    });
  }
  return places;
};

/** Changed words between all of `old` and the first `j` of `text`, for every
 * `j` (mirrors `edits` in overlay_edit.rs). */
const edits = (old: string[], text: string[]): number[] => {
  let row = Array.from({ length: text.length + 1 }, (_, j) => j);
  for (const key of old) {
    const next = [row[0] + 1];
    for (let j = 1; j < row.length; j++) {
      const swapped = row[j - 1] + (key === text[j - 1] ? 0 : 1);
      next.push(Math.min(swapped, row[j] + 1, next[j - 1] + 1));
    }
    row = next;
  }
  return row;
};

const keysOf = (text: string) => words(text).map(({ amount }) => amount);

/** Where in `text`, an edit of `old`, what follows the first `k` words of `old`
 * can begin: the places that are as likely as any other. */
const likelyPlaces = (old: string[], k: number, text: string[]): number[] => {
  const first = edits(old.slice(0, k), text);
  const last = edits(old.slice(k).reverse(), [...text].reverse()).reverse();
  const costs = first.map((cost, j) => cost + last[j]);
  const least = Math.min(...costs);
  return costs.flatMap((cost, j) => (cost === least ? [j] : []));
};

/** The one place of `likelyPlaces`, unless there are two. */
const certainPlace = (
  old: string[],
  k: number,
  text: string[],
): number | undefined => {
  const [at, other] = likelyPlaces(old, k, text);
  return other === undefined ? at : undefined;
};

/** Where `edited` still has `then`, the number it began at the end of. That is
 * the last one after the same word as in `before`, the same speech, when there
 * is one more of those than were said earlier; else the one that stands where
 * the number stood; else the last one, when there is one more of them. */
const keptNumber = (
  edited: string,
  then: string,
  before: string,
  withItsUnit = false,
): Place | undefined => {
  const places = placesOf(edited, then).reverse();
  const all = words(before);
  const numberAt = all.length - numberWords(before);
  const wordBefore = all[numberAt - 1]?.key;
  const old = [...keysOf(before).slice(0, numberAt), ...keysOf(then)];
  const stood = certainPlace(old, numberAt, keysOf(edited));
  const there = places.find((place) => place.index === stood);
  // An earlier "5 dollars" is "$5" in `before`, so only the place tells.
  if (withItsUnit) return there;
  const earlier = placesOf(
    before.slice(0, all[numberAt]?.start ?? before.length),
    then,
  );
  const afterSame = (list: Place[]) =>
    list.filter((place) => place.wordBefore === wordBefore);
  const same = afterSame(places);
  if (same.length > afterSame(earlier).length) return same[0];
  const more = places.length > earlier.length || !/\p{N}/u.test(then);
  return there ?? (more ? places[0] : undefined);
};

/** `edited` with the number the edit began at the end of as `before`, the same
 * speech in the newest preview, has it, wherever the edit left it: "20" is
 * "$20" once "dollars" was said, and "twenty" is "25" once "five" was. A number
 * the edit changed is that one only while the edit still ends in it. `marks`
 * lose the sign that is the number's ("20%", "500 €"). Mirrors `settle_number`
 * in overlay_edit.rs. */
export function settleNumber(
  edited: string,
  base: string,
  before: string,
  marks: string,
): { head: string; marks: string } {
  const settled = settle(
    folded(edited),
    folded(base),
    folded(before),
    folded(marks),
  );
  return written({ head: settled.head, marks: settled.marks });
}

/** A number that ends in one of its own words. */
const NUMBER_WORD =
  /(?:^|[\s-])(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|(?:thir|four|fif|six|seven|eigh|nine)teen|(?:twen|thir|for|fif|six|seven|eigh|nine)ty|(?:hundred|thousand|(?:m|b|tr)illion)s?)$/i;

/** Whether `then`, a number in words, has the word that is its sign now: the
 * "dollars" of "twenty five dollars". The edit did away with that. */
const saysUnit = (then: string, now: string): boolean => {
  if (/\p{N}/u.test(then) || !HAS_SIGN.test(now)) return false;
  if (NUMBER_WORD.test(then)) return false;
  const digits = plain(partsOf(now).amount);
  const said = digits.replace(/0/g, "").length;
  const isOne = digits.length < 3 && (said < 2 || digits.startsWith("1"));
  const most = isOne ? 1 : said * 2 - (digits.length < 3 ? 2 : 0);
  return words(then).length > most;
};

/** The "million" said on to a number that the edit has other words for: "three"
 * or "several" typed over the "2" of "2 million". */
const scaleSince = (
  edited: string,
  base: string,
  then: string | undefined,
  now: string,
): string => {
  const scale = /\ufdd2\p{L}+$/u.exec(now)?.[0] ?? "";
  const was = NUMERALS.get(then?.toLowerCase() ?? "") ?? then;
  // "Three million" typed over "2" has its own already.
  const last = cutWords(edited).pop()?.key ?? "";
  const isOwn = POWERS.has(last) || base.startsWith(edited);
  return was + scale === now && !isOwn ? scale : "";
};

const settle = (
  edited: string,
  base: string,
  before: string,
  marks: string,
  /** What the edit made of the number, for the text it began from. */
  own?: string,
): { head: string; marks: string; own?: string } => {
  before = withUnitOn(twoNumbers(before, base), lastNumber(base));
  const now = lastNumber(before);
  if (!now) return { head: edited, marks };
  const unsigned = marks.replace(CLOSES_NUMBER, "");
  const parts = inParts(base, before);
  if (parts) {
    // Only where the edit left all of them do they become that number.
    const place = keptNumber(edited, parts, before, true);
    if (!place) return { head: edited, marks: unsigned };
    const end = edited.slice(place.at + place.said.length);
    return { head: edited.slice(0, place.at) + now + end, marks: unsigned };
  }
  const both = grownUnit(base, before);
  const then =
    lastNumber(base) ??
    (both && keptNumber(edited, both, before, true)
      ? both
      : saidAs(base, before));
  // The rest compares every word.
  if (unsigned === marks && (!then || now === then))
    return { head: edited, marks };
  const kept = then
    ? keptNumber(edited, then, before, then === both)
    : undefined;
  const place = (then && kept) || changedNumber(edited, before, then);
  if (!place) {
    // Nothing is left of the number to take a "pm" said since: "At five".
    const half = then && !halfOf(then) ? halfOf(now) : undefined;
    const takes = half !== undefined && !halfOf(edited);
    const head = takes ? `${edited} ${half}`.trimStart() : edited;
    return {
      head: head + scaleSince(edited, base, then, now),
      marks: unsigned,
    };
  }
  const start = edited.slice(0, place.at);
  const end = edited.slice(place.at + place.said.length);
  // A number that wasn't there before the edit has only a sign to give.
  const was = then ?? withoutSign(now);
  const mine = own ?? place.said;
  const isSigned =
    (ENDS_IN_CURRENCY.test(start) && !HAS_SIGN.test(was)) ||
    (mine !== was && saysUnit(was, now));
  const is = isSigned ? withoutSign(now) : now;
  const since = numberSince(was, mine, is);
  const number = own === undefined ? since.number : since.base;
  // The last point of "6 p.m." ends the sentence too.
  const isEnded = /[ap]\.m\.$/iu.test(number) && end.startsWith(".");
  return {
    head: start + number + end.slice(isEnded ? 1 : 0),
    marks: unsigned,
    own: place.said,
  };
};

/** `text` with more space between the numbers it ends in, where `base` has them
 * as two: "12 500" is no 12,500 in "District 12 500" after "District 12 5". */
const twoNumbers = (text: string, base: string): string => {
  const count = numberWords(text);
  const [now, old] = [words(text), words(base)];
  const last = now[now.length - 1];
  const isTwo =
    count > 1 &&
    /^\p{N}/u.test(last.key) &&
    numberWords(base) === 1 &&
    old.length === now.length &&
    old[old.length - 2]?.key === now[now.length - 2]?.key;
  return isTwo
    ? `${text.slice(0, last.start)} ${text.slice(last.start)}`
    : text;
};

/** The number `edited` ends in, where the one `before` ends in stood. */
const changedNumber = (
  edited: string,
  before: string,
  then: string | undefined,
) => {
  const numbers = (text: string) =>
    words(text).filter(({ key }) => /^\p{N}/u.test(key)).length;
  if (!numberWords(edited) || numbers(edited) > numbers(before)) return null;
  // Deleted with all that followed it, it leaves nothing to another number.
  const [old, left] = [keysOf(before), keysOf(edited)];
  const numberAt = old.length - numberWords(before);
  if (certainPlace(old, numberAt, left) === left.length) return null;
  const last = lastWords(edited, numberWords(edited));
  // One the edit left as it was is another one: "Room 5" of "Room 5 costs 5".
  const isOther = last && then && withoutSign(last.said) === withoutSign(then);
  return isOther ? null : last;
};

/** The new speech in `text` after the part `base` covered, trimmed, that part
 * (`before`), and what stands between the edit and it, as in `text`: the marks
 * `base` didn't end in yet ("yes" became "yes, and"), and a space, a new
 * paragraph, or nothing in a script written without spaces. A symbol that joins
 * the two ("function/API") is in `marks` and not in `before`, and `guess` is what
 * `base` ended in where a symbol is now ("function.", "5." before "5 + 2"). */
export function newSpeech(
  base: string,
  text: string,
  rest = "",
): {
  before: string;
  tail: string;
  marks: string;
  gap: string;
  guess: string;
  /** Whether the edit has the name of the symbol that is there now. */
  isNamed: boolean;
  text: string;
} {
  const spaced = withSums(text, base + rest);
  const { isSymbol, ...speech } = speechAfter(
    folded(base),
    folded(spaced),
    rest,
  );
  return { ...written(speech), isNamed: isSymbol, text: spaced };
}

/** The symbols that some words are written as. */
const SYMBOLS = new Map([
  ["plus", "+"],
  ["minus", "-\u2013\u2212"],
  ["times", "*\u00d7"],
  ["by", "/\u00f7"],
  ["over", "/\u00f7"],
  ["slash", "/"],
  ["equals", "="],
  ["and", "&"],
  ["at", "@"],
]);
/** Whether `marks` are the symbol that `key` is written as. */
const isSymbolOf = (key: string, marks: string): boolean => {
  const mark = marks.trim();
  return mark.length === 1 && !!SYMBOLS.get(key)?.includes(mark);
};

/** `text` with space around the symbol of each sum that `base` has in words:
 * "5-3" after "5 minus" is two numbers. */
const withSums = (text: string, base: string): string => {
  const list = cutWords(folded(base));
  const within = inNumbers(list);
  let done = 0;
  list.forEach(({ key }, i) => {
    const symbols = SYMBOLS.get(key);
    let end = i;
    // "Plus" can be in the number itself, and "divided" stands before "by".
    if (key === "by" && list[i - 1]?.key === "divided") end -= 1;
    if (!symbols) return;
    // The number before it, not the one before that: "25 minus 5 plus".
    let from = end;
    while (from > 0 && within[from - 1] && !SYMBOLS.has(list[from - 1].key))
      from -= 1;
    const said = digitsOf(list, from, end);
    if (said === "") return;
    // One with space around it already is done: the next one is another sum.
    const sum =
      /(\p{N}[\p{N}.,]*)( ?)([-+*/=\u00d7\u00f7\u2013\u2212])\2(?=\p{N})/gu;
    const found = [...text.matchAll(sum)].find(
      ([, number, , symbol], n, all) =>
        all[n].index >= done &&
        symbols.includes(symbol) &&
        number.replace(/[.,]/gu, "") === said,
    );
    if (!found) return;
    const spaced = `${found[1]} ${found[3]} `;
    const after = text.slice(found.index + found[0].length);
    text = text.slice(0, found.index) + spaced + after;
    done = found.index + spaced.length;
  });
  return text;
};

/** The most words the name of a symbol has: "greater than sign". */
const MOST_IN_NAME = 3;
/** Where the speech after a symbol begins in `text` when `base` ends in the name
 * it was said with. */
const namedSymbolAt = (
  base: string,
  text: string,
  rest: string,
): number | undefined => {
  const list = cutWords(base);
  if (withoutNames(list, cutWords(text), text).endsInQuote)
    return tailStart(base, text, rest);
  if (!HAS_APART.test(text) && !HAS_SYMBOL.test(text)) return undefined;
  const last = list[list.length - 1]?.key ?? "";
  const isDivided = last === "by" && list[list.length - 2]?.key === "divided";
  const most = Math.min(MOST_IN_NAME, list.length);
  for (let count = isDivided ? 2 : 1; count <= most; count++) {
    const begun = base.slice(0, list[list.length - count].start);
    const at = tailStart(begun, text, rest);
    const until = text.slice(0, at).trimEnd().replace(GUESSED_END, "");
    const isKnown = count === (isDivided ? 2 : 1) && SYMBOLS.has(last);
    if (
      isKnown
        ? isSymbolOf(last, afterWords(until))
        : cutWords(text.slice(at))[0]?.key !== last &&
          isNamed(begun, until, list.slice(-count))
    )
      return at;
  }
  return undefined;
};
/** Whether `until` ends in the symbol `name` is the name of, right after the word
 * that `begun` ends in. */
const isNamed = (begun: string, until: string, name: Word[]): boolean => {
  if (!STANDS_APART.test(until) || STANDS_APART.test(begun)) return false;
  const [was, is] = [begun, until].map((text) => cutWords(text).pop()?.key);
  return was === is && isNameOf(name, until);
};

const speechAfter = (base: string, text: string, rest: string) => {
  // "5 plus" is "5 +" now: the symbol is not new, and the edit has a word there.
  const symbolAt = namedSymbolAt(base, text, rest);
  const isSymbol = symbolAt !== undefined;
  const start = symbolAt ?? tailStart(base, text, rest);
  const before = text.slice(0, start);
  const tail = text.slice(start).trim();
  const space = /\s*$/u.exec(before)?.[0] ?? "";
  const breaks = space.replace(/[^\n]/gu, "");
  const marks = afterWords(before);
  const usual = before.trim() === "" || space !== "" || isSymbol ? " " : "";
  // A sign that is another one now ("°C" for "°"), or part of the word
  // ("20%OFF"), is not among the marks there were.
  const ended = isSymbol ? marks.replace(GUESSED_END, "") : afterWords(base);
  const sign = CLOSES_NUMBER.exec(ended)?.[0] ?? "";
  const seen = marks.startsWith(sign) ? ended : ended.slice(sign.length);
  const joint =
    tail === "" || isSymbol ? "" : (JOINT_END.exec(before)?.[1] ?? "");
  let guess = "";
  let said = marks.startsWith(seen) ? marks.slice(seen.length) : "";
  const guessed = GUESSED_END.exec(seen)?.[0] ?? "";
  // A full stop or colon before a space is another guess, no symbol.
  const isGuess = (rest: string) =>
    joint === "" && /^\s*[.:\u2026]+$/u.test(rest);
  if (tail !== "" && guessed !== "" && isGuess(said)) said = "";
  if (guessed !== "" && !marks.startsWith(seen)) {
    const own = seen.slice(0, seen.length - guessed.length);
    const rest = marks.startsWith(own) ? marks.slice(own.length) : "";
    // Or the sign of the number there: "20." became "20%".
    const replaces =
      (tail !== "" && ONLY_JOINS.test(rest)) || CLOSES_NUMBER.test(rest);
    if (replaces && !isGuess(rest)) [said, guess] = [rest, guessed];
    // Or the word that goes on with no space: "20%." became "20%OFF".
    else if (
      tail !== "" &&
      space === "" &&
      joint === "" &&
      !SENTENCE_MARK.test(marks)
    )
      guess = guessed;
  }
  // One that was there already, for an edit that ends without it.
  if (said === "" && joint.length === 1) {
    said = joint;
    if (!marks.startsWith(seen)) guess = guessed;
  }
  // With nothing said after it, only a sign: the end of a sentence is the edit's.
  if (tail === "" && guess === "") said = said.replace(PLAIN_END, "");
  return {
    before: before.slice(0, before.length - joint.length),
    tail,
    marks: said,
    gap: before.trim() === "" ? usual : breaks || usual,
    guess,
    isSymbol,
  };
};

/** `edited` without the mark of `newSpeech` that a joining symbol replaced. */
export function withoutGuess(edited: string, guess: string): string {
  const head = edited.trimEnd();
  return guess !== "" && head.endsWith(guess)
    ? head.slice(0, -guess.length)
    : edited;
}

/** Whether `a` and `b` are one letter, a capital or not. */
const isSameLetter = (a: string, b: string): boolean =>
  a.toLowerCase() === b.toLowerCase();

/** `word` without the marks at its end. */
const lettersOf = (word: string): string => word.replace(MARKS_ONLY_END, "");
const MARKS_ONLY_END = /[\p{P}\p{S}]+$/u;

/** The words an edit left at the end that are taken from the newest text again. */
const TAKEN_AGAIN = 3;
/** Where the last words of `base` that the edit left alone can begin, in both
 * texts, the likeliest first: what an edit of another word has after it is what
 * was said, however it is written by then.
 * Empty when the edit is of the end itself. */
const leftAlone = (
  edited: string,
  base: string,
  text: string,
): { edited: number; base: number }[] => {
  const [mine, old] = [edited.trimEnd(), base.trimEnd()];
  const most = Math.min(mine.length, old.length);
  let begun = 0;
  while (begun < most && mine[begun] === old[begun]) begun += 1;
  // Whole words only: "twenty" doesn't begin like the "to" before it.
  const goesOn = (text: string) =>
    /[\p{L}\p{M}\p{N}]{2}/u.test(text.slice(begun - 1, begun + 1));
  while (begun > 0 && (goesOn(mine) || goesOn(old))) begun -= 1;
  // What was deleted can read like what stands before it: "and 5" of "5 and 5".
  let same = 0;
  while (
    same < most - begun &&
    mine[mine.length - 1 - same] === old[old.length - 1 - same]
  )
    same += 1;
  // "Now we" for "We": only the capital went.
  const isLowered =
    same === old.length - 1 &&
    mine.length > old.length &&
    isSameLetter(mine[mine.length - 1 - same], old[0]);
  if (isLowered) same += 1;
  if (same === 0) return [];
  // With only a sign added to the edit, let the usual end rule attach it.
  // Taking the last word again would also take a guessed full stop.
  const marks = afterWords(text);
  if (
    HAS_SYMBOL.test(marks) &&
    isSameLetter(text.trimEnd().slice(0, -marks.length), mine)
  )
    return [];
  const list = cutWords(folded(old));
  const typed = cutWords(folded(mine));
  const isStart = new Set(typed.map(({ start }) => start));
  const shift = mine.length - old.length;
  // After the same space, or one that is new where the text began: "part time"
  // that became "part-time" is one word.
  const isAfterSame = (start: number) =>
    start + shift === 0 ||
    (start === 0
      ? /\s/u.test(mine[shift - 1])
      : mine[start + shift - 1] === old[start - 1]);
  const first = list.findIndex(
    ({ start }) =>
      start >= old.length - same &&
      isStart.has(start + shift) &&
      isAfterSame(start),
  );
  if (first < 0) return [];
  // Not in a number or right after one, in a row of a script written without
  // spaces, nor where one word can be written on to the other: what stands
  // before is looked for as it is.
  const within = inNumbers(list);
  const said = new Set(cutWords(folded(text)).map(({ key }) => key));
  const starts = list.flatMap(({ key, run }, i) => {
    const isPart =
      run > 1 ||
      within[i] > 1 ||
      (within[i - 1] ?? 0) > 0 ||
      (SHORT.has(key) && !canBeShort(key, said)) ||
      POWERS.has(key) ||
      said.has((list[i - 1]?.key ?? "") + key);
    return i >= first && (i === 0 || !isPart) ? [i] : [];
  });
  const last = list.length - TAKEN_AGAIN;
  // The "and" an edit put between two numbers parts them.
  const isParted = LINKS.has(list[first - 1]?.key ?? "");
  const sorted = [
    ...starts.filter((i) => i <= last).reverse(),
    ...starts.filter((i) => i > last),
    ...(isParted ? [first] : []),
  ];
  return sorted.flatMap((from) => {
    const at = list[from].start;
    // What was typed on to the number is the edit's: "€ 500" or "1 500" for
    // "500".
    const before = typed.filter(({ start }) => start < at + shift).pop();
    const isTypedOn =
      isOfNumber(before?.key ?? "") && isOfNumber(list[from].key);
    const isSigned = ENDS_IN_CURRENCY.test(mine.slice(0, at + shift));
    return isTypedOn || isSigned ? [] : [{ edited: at + shift, base: at }];
  });
};

/** Whether `a` and `b` begin with the same word, or both with a number. */
const beginAlike = (a: string, b: string): boolean => {
  const [one, other] = [a, b].map((text) => cutWords(folded(text))[0]?.key);
  if (one === undefined || other === undefined) return false;
  if (one === other || canBeShort(one, new Set([other]))) return true;
  if (isUnitShort(one, other)) return true;
  return isOfNumber(one) && isOfNumber(other) && !POWERS.has(other);
};

/** How many numbers `text` has. The "am" of "I am" is none. */
const numbersIn = (text: string): number => {
  const list = cutWords(folded(text));
  const within = inNumbers(list);
  const isEnd = (count: number, i: number) => (within[i + 1] ?? 0) <= count;
  return within.filter(
    (count, i) =>
      count > 0 &&
      isEnd(count, i) &&
      digitsOf(list, i + 1 - count, i + 1) !== "",
  ).length;
};

/** Whether `a` and `b` are the same words, so whatever stands after `b` is what
 * stood after `a`, in other words by now ("cinco mil" for "5.000"). */
const haveSameWords = (a: string, b: string): boolean => {
  const [one, other] = [a, b].map((text) => cutWords(folded(text)));
  return (
    one.length === other.length &&
    one.every(({ key }, i) => key === other[i].key)
  );
};

/** Whether `a` and `b` end between the same two words. A symbol there can be a
 * word of the other text ("@" for "at"), or make one word of two ("T-shirt"). */
const endAlike = (a: string, b: string, rest: string): boolean => {
  const [marks, others] = [a, b].map((text) => afterWords(folded(text)));
  const last = cutWords(folded(a)).pop()?.key ?? "";
  const next = cutWords(folded(rest))[0]?.key ?? "";
  if (isSymbolOf(last, others) || isSymbolOf(next, others)) return true;
  const [one, other] = [marks, others].map((marks) =>
    marks
      .replace(CLOSES_NUMBER, "")
      .replace(
        /[.,!?;:\u2026\u3001\u3002\uff01\uff0c\uff0e\uff1a\uff1b\uff1f\s]/gu,
        "",
      ),
  );
  const isApart = (text: string) => text === "" || /\s$/u.test(text);
  return one === other && isApart(a) === isApart(b);
};

/** Whether `a` and `b` end in the same word or nearly ("raisd" for "raised"), or
 * both in a number. */
const isAfterAlike = (one: Word[], other: Word[]): boolean => {
  const [was, is] = [one[one.length - 1]?.key, other[other.length - 1]?.key];
  if (was === undefined || is === undefined) return was === is;
  if (was === is || (isOfNumber(was) && isOfNumber(is))) return true;
  return likeness(one, other, 1) < Infinity;
};
/** The marks `text` begins with, but quotes and the sign of a number. */
const opened = (text: string) =>
  /^[\p{P}\p{S}\s]*/u
    .exec(text)?.[0]
    .replace(ANY_SIGN, "")
    .replace(/["'\u2018-\u201f\s]/gu, "");

/** The words an edit left alone after itself that `text` has too, and `text` cut
 * where they start. With as many numbers before it a cut is not inside one of
 * them, so such a cut goes first. */
const cutFound = (edited: string, base: string, text: string) => {
  let other;
  for (const alone of leftAlone(edited, base, text)) {
    const begun = base.slice(0, alone.base);
    const rest = base.slice(alone.base);
    const first = newSpeech(begun, text, rest);
    const said = text.trimEnd();
    const cut = said.slice(0, said.length - first.tail.length);
    if (first.tail === "" || !(first.isNamed || endAlike(begun, cut, rest)))
      continue;
    // A mark the person typed or took away there is theirs.
    const [own, old] = [edited.slice(0, alone.edited), begun].map((text) =>
      afterWords(text).trim(),
    );
    if (own !== old && /^[\s.,!?;:\u2026]+$/u.test(first.marks))
      first.marks = "";
    const isSame = haveSameWords(begun, first.before);
    if (!isSame && !beginAlike(rest, first.tail)) continue;
    const isSure =
      isAfterAlike(cutWords(folded(begun)), cutWords(folded(cut))) &&
      opened(rest) === opened(said.slice(cut.length)) &&
      numbersIn(begun) === numbersIn(first.before);
    if (isSame || isSure) return { alone, first };
    other ??= { alone, first };
  }
  return other;
};

/** What `text` has after `begun`, where it begins with that, letter for letter
 * but for capitals and the marks at its end; not in a word or a number. */
const restAfter = (text: string, begun: string): string | undefined => {
  const head = begun.trim();
  // A separate operator is part of the edit, even a dash used as minus.
  return (
    restOf(text, head) ??
    (STANDS_APART.test(head)
      ? undefined
      : restOf(text, head.replace(PLAIN_END, "")))
  );
};
const restOf = (text: string, said: string): string | undefined => {
  const now = text.trimStart();
  const rest = now.slice(said.length);
  const isSame = said !== "" && isSameLetter(now.slice(0, said.length), said);
  // A sign can finish the word ("50%"), but not start another part ("50+2").
  return isSame && /^(?:\u00b0[CF])?[\p{P}\p{S}]*(?:\s|$)/u.test(rest)
    ? rest
    : undefined;
};
/** `text` with its last word once: "go" for "go go". */
const saidOnce = (text: string): string =>
  text.replace(/(^|\s)(\S+)(?:\s+\2)+$/iu, "$1$2");

/** Match the words kept before a filler, even if "we are" is "we're" by
 * now. A word typed there can be an insertion or the next word itself. */
const afterFiller = (
  edited: string,
  base: string,
  was: Word[],
  text: string,
) => {
  const filler = was[was.length - 1];
  if (!filler) return undefined;
  const before = base.slice(0, filler.start).trimEnd();
  const kept = edited.startsWith(before)
    ? before
    : before.replace(GUESSED_END, "");
  const gone = base.slice(kept.length);
  if (!IS_FILLER.test(kept ? gone : " " + gone) || !edited.startsWith(kept))
    return undefined;
  const added = edited.slice(kept.length);
  if (kept && added && !/^\s/u.test(added)) return undefined;
  const typed = cutWords(added);
  if (added && typed.length !== 1) return undefined;
  // Match a literal prefix before splitting it into words. A currency before
  // a number can read differently once that number follows it.
  const direct = kept ? restOf(text, kept) : " " + text.trimStart();
  const now = cutWords(direct ?? text);
  let j = 0;
  for (let i = 0; direct === undefined && i < was.length - 1; i++) {
    const word = now[j++];
    if (!word) return undefined;
    if (word.key === was[i].key) continue;
    if (i + 1 >= was.length - 1 || !isShortFor(was, i + 1, word))
      return undefined;
    i++;
  }
  const next = now[j];
  if (next?.key === filler.key) return undefined;
  if (added && next) {
    // Compare the longer word in full. A short word can be just its ending.
    const alike =
      [...typed[0].key].length >= [...next.key].length
        ? isAfterAlike(typed, [next])
        : isAfterAlike([next], typed);
    if (alike || IS_FILLER.test(" " + next.key)) return undefined;
  }
  if (direct !== undefined) return direct;
  const prefix = text
    .slice(0, now[j]?.start ?? text.length)
    .replace(PLAIN_END, "");
  return restOf(text, prefix.trim());
};
/** What comes after `edited` where the newest text begins with it, and not with
 * `base`: "flower" corrected to "flour" is "flour" by now. So is a word added at
 * the end that was said then. A word deleted there stays out, but where the edit
 * only took away a filler, a word said twice, or the name of a mark that stands
 * there by now. */
const saidByNow = (
  edited: string,
  base: string,
  text: string,
): string | undefined => {
  const isOther =
    edited.startsWith(base) || restOf(text, base.trim()) === undefined;
  const [was, mine] = [base, edited].map((text) => cutWords(text));
  const more = was.slice(mine.length);
  const last = mine[mine.length - 1]?.key;
  const isAgain =
    base.startsWith(edited) &&
    more.length > 0 &&
    more.every(({ key }) => key === last);
  const rest =
    restAfter(text, edited) ??
    (isAgain ? restAfter(text, saidOnce(edited)) : undefined);
  if (edited === base || !isOther) return undefined;
  if (rest === undefined) return afterFiller(edited, base, was, text);
  const next = cutWords(rest)[0]?.key;
  if (!base.startsWith(edited)) {
    const isBack = was[was.length - 1]?.key === next;
    return isBack && mine.length < was.length ? undefined : rest;
  }
  const gone = base.slice(edited.length);
  if (more.some(({ key }) => key === next)) return undefined;
  // The same name can be one word or several, with spaces or hyphens.
  const name = more.map(({ key }) => key).join("");
  const isMark =
    /^\s/u.test(gone) &&
    MARK_NAMES.get(rest[0])?.some((mark) => mark.replace(/ /g, "") === name);
  return isAgain || isMark || IS_FILLER.test(gone) ? rest : undefined;
};

/** `edited`, begun from `base`, as it will be pasted now that `speech` is what
 * was said since, and what stands between it and the new words. `base` is the
 * text to go on from when the edit goes on from `head`, and `baseGap` what
 * stands after that. */
export function joinEdit(
  edited: string,
  base: string,
  speech: ReturnType<typeof newSpeech>,
): { head: string; gap: string; base: string; baseGap: string; tail: string } {
  const mine = edited.trimEnd();
  const rest = saidByNow(mine, base.trimEnd(), speech.text);
  if (rest !== undefined) {
    const marks = /^\S*/u.exec(rest)![0];
    const tail = rest.slice(marks.length).trim();
    const space = /^\s*/u.exec(rest.slice(marks.length))![0];
    const gap = tail && (space.replace(/[^\n]/gu, "") || " ");
    // The edit owns the sentence ending. A sign belongs to the word itself.
    const word = mine.replace(PLAIN_END, "");
    const end = mine.slice(word.length);
    const sign = marks.replace(PLAIN_END, "");
    // A sign taken off the replaced words stays off, even if it moved sides.
    const removed = sign && base.split(sign).length > word.split(sign).length;
    const after = marks.slice(sign.length);
    // A closing quote alone leaves room for a comma after it.
    const closing =
      tail && (!end || closesPair(word, end[0]))
        ? after
        : [...after].filter((mark) => closesPair(mine, mark)).join("");
    const head = word + (removed ? "" : sign) + end + closing;
    // A click adds the tail to both texts. Keep what was corrected even when
    // the preview now agrees, or the click looks like an untouched selection.
    return { head, gap, base: base.trimEnd(), baseGap: gap, tail };
  }
  const found = cutFound(edited, base, speech.text);
  if (found) {
    const { alone, first } = found;
    // The first word has the capital the edit gave it, or none; one that is the
    // same word is written as in the edit ("ok" for "OK").
    const typed = edited.slice(alone.edited);
    const cased = (text: string) => {
      const [own, now] = [typed, text].map((text) => /^\S*/u.exec(text)![0]);
      const word = lettersOf(own);
      if (alone.base !== 0 || !isSameLetter(own[0], now[0] ?? "")) return text;
      return lettersOf(now).toLowerCase() === word.toLowerCase()
        ? word + text.slice(word.length)
        : typed[0] + text.slice(1);
    };
    const joined = joinEnd(
      edited.slice(0, alone.edited),
      base.slice(0, alone.base),
      first,
    );
    const said = speech.text.trimEnd();
    const end = said.length - speech.tail.length;
    const at = said.length - first.tail.length;
    if (at >= end) return { ...joined, tail: cased(first.tail) };
    const again = said.slice(at, end);
    const kept = again.trimEnd();
    const space = again.slice(kept.length);
    const gap = space.replace(/[^\n]/gu, "") || (space && " ");
    return {
      head: joined.head + joined.gap + cased(kept),
      gap,
      base: joined.base + joined.baseGap + kept,
      baseGap: gap,
      tail: speech.tail,
    };
  }
  return { ...joinEnd(edited, base, speech), tail: speech.tail };
}

const joinEnd = (
  edited: string,
  base: string,
  speech: ReturnType<typeof newSpeech>,
): { head: string; gap: string; base: string; baseGap: string } => {
  const joined = join(edited, base, speech);
  const begun = join(base, base, speech, joined.own);
  return {
    head: joined.head,
    gap: joined.gap,
    base: speech.tail === "" ? begun.head : signedAs(begun.head, speech.before),
    baseGap: begun.gap,
  };
};

/** `base` without the sign of the number it ends in where `before` has none: the
 * word for it comes next, and "$5 dollars" is nothing anyone said. */
const signedAs = (base: string, before: string): string => {
  const text = folded(base);
  const count = numberWords(text);
  const number = count ? lastWords(text, count) : null;
  const heard = lastNumber(folded(before));
  if (!number || !heard || !HAS_SIGN.test(number.said) || HAS_SIGN.test(heard))
    return base;
  const end = text.slice(number.at + number.said.length);
  return unfolded(text.slice(0, number.at) + withoutSign(number.said) + end);
};

/** A word for how much of a number there is that is written with a point. */
const SHORT_SCALE =
  /\p{N}\s(mio|mrd|mln|mld|bn|mn|tn|\u043c\u043b\u043d|\u043c\u043b\u0440\u0434)\.$/iu;

const join = (
  edited: string,
  base: string,
  speech: ReturnType<typeof newSpeech>,
  own?: string,
): { head: string; gap: string; own?: string } => {
  const settled = settle(
    folded(withoutGuess(edited, speech.guess).trimEnd()),
    folded(base.trimEnd()),
    folded(speech.before),
    folded(speech.marks),
    own,
  );
  // The point of "3 Mio." goes with it where the edit has another word.
  const short = SHORT_SCALE.exec(speech.before.trimEnd())?.[1] ?? "";
  const isGone =
    short !== "" &&
    settled.marks.startsWith(".") &&
    !settled.head.toLowerCase().endsWith(short.toLowerCase());
  const { head, marks } = written({
    head: settled.head,
    marks: settled.marks.slice(isGone ? 1 : 0),
  });
  // Nothing stands before the new words once the edited text is all deleted.
  if (head === "") return { head, gap: "" };
  const after = marksFor(head, marks);
  // The end of a sentence is the edit's, with nothing said after it.
  if (speech.tail === "" && GUESSED_END.exec(after)?.index === 0)
    return { head: head + after, gap: "", own: settled.own };
  return { head, gap: after + (speech.tail && speech.gap), own: settled.own };
};

/** Where in `text` the point after `shown` is. The preview draws the words of
 * `text` with one space between them, where the text can have a new
 * paragraph. */
export function offsetInText(shown: string, text: string): number {
  let ink = shown.replace(/\s/gu, "").length;
  let at = 0;
  while (ink > 0 && at < text.length) {
    if (/\S/u.test(text[at])) ink -= 1;
    at += 1;
  }
  if (/\s$/u.test(shown))
    while (at < text.length && /\s/u.test(text[at])) at += 1;
  return at;
}

const TOUCHES_UNSPACED = [
  new RegExp(`${UNSPACED}$`, "u"),
  new RegExp(`^${UNSPACED}`, "u"),
];

/** Whether the preview's final part and the part still changing meet with no
 * space between them. */
export function meetUnspaced(committed: string, tentative: string): boolean {
  const [before, after] = [committed.trim(), tentative.trim()];
  return (
    before !== "" &&
    after !== "" &&
    (TOUCHES_UNSPACED[0].test(before) || TOUCHES_UNSPACED[1].test(after))
  );
}

/** The preview's final part and the part still changing as one text, with no
 * space where either side is a script written without them (mirrors
 * `join_transcripts` in src-tauri/src/audio_toolkit/chunking.rs). */
export function joinPreview(committed: string, tentative: string): string {
  const [before, after] = [committed.trim(), tentative.trim()];
  const gap = before && after && !meetUnspaced(before, after) ? " " : "";
  return `${before}${gap}${after}`;
}

/** Where the caret goes in the edit: a character offset, or all text selected. */
export type CaretSpot = number | "all";

/** Puts the caret at `spot` in `el`'s text, clamped to its length. */
export function placeCaret(el: HTMLElement, spot: CaretSpot) {
  const range = document.createRange();
  const node = el.firstChild;
  if (spot === "all") {
    range.selectNodeContents(el);
  } else if (node) {
    range.setStart(node, Math.min(spot, node.textContent?.length ?? 0));
    range.collapse(true);
  } else {
    return;
  }
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
}

/** An arrow the Ghost Bar edit box understands. */
export type EditArrow = "left" | "right" | "up" | "down";

/** The `Selection.modify` arguments that move the caret one step for `key`.
 * Left and right are where the caret goes on screen, in right-to-left text
 * too. */
export function arrowMove(key: string): {
  direction: "backward" | "forward" | "left" | "right";
  granularity: "character" | "line";
} | null {
  switch (key) {
    case "left":
    case "ArrowLeft":
      return { direction: "left", granularity: "character" };
    case "right":
    case "ArrowRight":
      return { direction: "right", granularity: "character" };
    case "up":
    case "ArrowUp":
      return { direction: "backward", granularity: "line" };
    case "down":
    case "ArrowDown":
      return { direction: "forward", granularity: "line" };
    default:
      return null;
  }
}

/** Focuses the edit `el` without moving the text around it, as the browser does
 * to show the start of what is focused. */
export function focusInPlace(el: HTMLElement) {
  el.focus({ preventScroll: true });
}

/** Scrolls `view` just far enough to show the whole line the caret is in. */
export function showCaret(view: HTMLElement) {
  const selection = window.getSelection();
  if (!selection?.isCollapsed || !selection.anchorNode) return;
  const { anchorNode: node, anchorOffset: at } = selection;
  // A caret right after a line wraps can have no box of its own.
  const near = document.createRange();
  near.setStart(node, Math.max(0, at - 1));
  near.setEnd(node, at);
  const caret =
    selection.getRangeAt(0).getClientRects()[0] ??
    [...near.getClientRects()].pop();
  if (!caret) return;
  const line = parseFloat(getComputedStyle(view).lineHeight) || caret.height;
  const top = caret.top - Math.max(0, line - caret.height) / 2;
  const box = view.getBoundingClientRect();
  if (top < box.top) view.scrollTop -= Math.ceil(box.top - top);
  else if (top + line > box.bottom)
    view.scrollTop += Math.ceil(top + line - box.bottom);
}

/** Moves the caret one step for arrow `key`; false when `key` is no arrow. */
export function moveCaret(key: string): boolean {
  const move = arrowMove(key);
  if (!move) return false;
  window.getSelection()?.modify("move", move.direction, move.granularity);
  return true;
}
