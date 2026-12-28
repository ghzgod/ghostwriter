// The overlay's side of "edit the live text": which part of the newest preview
// is new speech beyond the text the user clicked into (mirrors `cut` in
// src-tauri/src/overlay_edit.rs, which does the same on the final decode), and
// the caret and keyboard handling of the edit box.

interface Word {
  key: string;
  start: number;
  /** How many characters of a script written without spaces stand in a row up
   * to and with this one, as many as one word can have; 0 for a spaced word. */
  run: number;
  /** How many of them a spaced word can turn into. More could be speech that
   * came after it, and losing that is worse than repeating a character. */
  taken: number;
}

// Currency signs, then the percent, per mille and degree signs, as every script
// writes them (mirrors `CURRENCIES` and `UNITS` in overlay_edit.rs).
const CURRENCIES =
  "$\\u00a2-\\u00a5\\u058f\\u060b\\u09f2\\u09f3\\u0e3f\\u17db\\u20a0-\\u20cf\\ufdfc\\ufe69\\uff04\\uffe0\\uffe1\\uffe5\\uffe6";
const UNIT_SIGNS =
  "%\\u2030\\u00b0\\u0609\\u060a\\u066a\\u2103\\u2109\\ufe6a\\uff05\\u{1d300}\\u{1d301}";
// One that belongs to the number beside it.
const SIGN = `[${CURRENCIES}${UNIT_SIGNS}]`;

// "°C" and "°F" are signs too, not words. Each stands as one character while
// texts are compared, as long as what it stands for, so every place in the text
// stays the same (mirrors `folded` in overlay_edit.rs).
const DEGREES: Record<string, string> = {
  "\u00b0C": "\u{1d300}",
  "\u00b0F": "\u{1d301}",
};
const folded = (text: string): string =>
  text.replace(/\u00b0[CF](?![\p{L}\p{N}])/gu, (sign) => DEGREES[sign]);
const unfolded = (text: string): string =>
  text.replace(/[\u{1d300}\u{1d301}]/gu, (sign) =>
    sign === DEGREES["\u00b0C"] ? "\u00b0C" : "\u00b0F",
  );
/** `parts` as they are written. */
const written = <T extends Record<string, string>>(parts: T): T =>
  Object.fromEntries(
    Object.entries(parts).map(([name, text]) => [name, unfolded(text)]),
  ) as T;
// The sign that says more than a "°" does.
const SCALE = new RegExp("^\\s*[\\u2103\\u2109\\u{1d300}\\u{1d301}]", "u");

// A character of a script written without spaces, or CJK punctuation: a word by
// itself (mirrors `is_unspaced` in src-tauri/src/audio_toolkit/chunking.rs).
const UNSPACED =
  "[\\p{Script=Han}\\p{Script=Hiragana}\\p{Script=Katakana}\\p{Script=Bopomofo}\\p{Script=Thai}\\p{Script=Lao}\\p{Script=Khmer}\\p{Script=Myanmar}\\u30fb\\u30fc\\u3000-\\u303f\\uff00-\\uffef]";
// A sign is never one by itself: "￥21" is one word, as "$21" is.
const ALONE = `(?!${SIGN})${UNSPACED}`;
const UNITS = new RegExp(`${ALONE}|(?:(?!${ALONE})\\S)+`, "gu");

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
  for (const { 0: unit, index } of text.matchAll(UNITS)) {
    const next = text.slice(index + unit.length, index + unit.length + 2);
    const at =
      !IS_UNSPACED.test(unit) && IS_UNSPACED.test(next)
        ? unit.search(OPENING_END)
        : -1;
    if (at > 0) {
      yield { unit: unit.slice(0, at), index };
      yield { unit: unit.slice(at), index: index + at };
    } else {
      yield { unit, index };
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

/** The words of `unit`, each with the symbol that joins it to the next. A
 * number stays whole ("2.5", "3:30"), but not a sum ("5+2"). */
function* splitJoined(unit: string, index: number) {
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
  for (const { unit, index } of parts) {
    const key = unit.replace(/[^\p{L}\p{N}]/gu, "").toLowerCase();
    const start: number = open?.end === index ? open.start : index;
    const joined = start !== index;
    open = null;
    if (!key) {
      const first = joined || /(^|\s)$/u.test(text.slice(0, index));
      if (opens(unit, first)) open = { start, end: index + unit.length };
      continue;
    }
    const longest = longestWord(unit);
    const joins = last.end === index && last.longest === longest;
    const before = joins ? (out[out.length - 1]?.run ?? 0) : 0;
    const run = Math.min(before + 1, longest);
    out.push({
      key,
      start,
      run,
      taken: Math.min(run, Math.floor((longest * 2) / 3)),
    });
    last = { end: index + unit.length, longest };
  }
  return out;
}

/** The most words one word is written as ("web site"). */
const MOST_JOINED = 3;

/** The most words a number in digits is said in, 0 for another word: "25" is
 * "twenty five", "125" is "one hundred and twenty five". */
const mostSaidIn = ({ key }: Word): number => {
  if (!/^\p{N}+$/u.test(key)) return 0;
  const digits = [...key].length;
  return digits > 2 ? Math.min(2 * digits - 1, LONGEST_RUN - 1) : digits;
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

/**
 * Offset in `text` where the speech beyond `base` begins: the start of word j,
 * where j minimizes the word-level edit distance between all of `base`'s words
 * and the first j words of `text` (on a tie the one it is most like, then the
 * larger j). A word of a script written without spaces is several of `words`:
 * put down as one spaced word, or the other way around, it is one revised word.
 * So is a number in digits for the words it was said in, and "web site" for
 * "website" is none.
 */
export function tailStart(base: string, text: string): number {
  const baseWords = cutWords(folded(base));
  const textWords = cutWords(folded(text));
  const m = textWords.length;
  const saidInOf = textWords.map(mostSaidIn);
  // The newest row first; only those a run of characters can reach back to.
  const rows = [Array.from({ length: m + 1 }, (_, j) => j)];
  baseWords.forEach((old, i) => {
    const next = [i + 1];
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
      } else if (old.run === 0) {
        for (let k = 2; k <= word.taken; k++)
          least = Math.min(least, rows[0][j - k] + 1);
      }
      if (word.run === 0 && old.run === 0) {
        const saidIn = saidInOf[j - 1];
        const most = Math.min(Math.max(MOST_JOINED, saidIn), i + 1);
        for (let k = 2; k <= most; k++) {
          const from = i + 1 - k;
          if (k <= MOST_JOINED && spells(baseWords, from, i + 1, word.key))
            least = Math.min(least, rows[k - 1][j - 1]);
          else if (
            k <= saidIn &&
            baseWords.slice(from, i + 1).every(hasNoDigit)
          )
            least = Math.min(least, rows[k - 1][j - 1] + 1);
        }
        for (let k = 2; k <= Math.min(MOST_JOINED, j); k++)
          if (spells(textWords, j - k, j, old.key))
            least = Math.min(least, rows[0][j - k]);
      }
      next[j] = least;
    }
    rows.unshift(next);
    rows.length = Math.min(rows.length, LONGEST_RUN);
  });
  const row = rows[0];
  const least = row.reduce((a, b) => Math.min(a, b));
  let best = { j: 0, apart: Infinity };
  row.forEach((distance, j) => {
    if (distance !== least) return;
    const apart = likeness(baseWords, textWords.slice(0, j), distance);
    if (apart <= best.apart) best = { j, apart };
  });
  return textWords[best.j]?.start ?? text.length;
}

/** What stands after the last word of `text`, a dash after a space included. */
const afterWords = (text: string) =>
  /[\p{P}\p{S}\s]*$/u.exec(text.trimEnd())?.[0] ?? "";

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
const HAS_SIGN = new RegExp(SIGN, "u");
const ENDS_IN_CURRENCY = new RegExp(`${CURRENCY}\\s*$`, "u");
const SIGN_BEFORE = new RegExp(`[-−]?${CURRENCY}[^\\S\\n]+$`, "u");
const NOT_ITS_SIGN = new RegExp(`(?:\\p{L}|${CURRENCY}|\\p{N}\\s*)$`, "u");
const SIGN_FIRST = new RegExp(`^(?:${SIGN}|[-−\\s])*`, "u");
const SIGN_LAST = new RegExp(`(?:${SIGN}|[-−\\s])*$`, "u");
const SIGN_AROUND = new RegExp(`^(?:${SIGN}|\\s)+|(?:${SIGN}|\\s)+$`, "gu");
const PLAIN_MARK = `(?:(?!${SYMBOL})[\\p{P}\\p{S}])`;
const HAS_SYMBOL = new RegExp(SYMBOL, "u");
const PLAIN_START = new RegExp(`^${PLAIN_MARK}+`, "u");
const PLAIN_END = new RegExp(`(?:${PLAIN_MARK}|\\s)+$`, "u");
// "5 +", a number with the start of what it is added to.
const OPERATOR_END = new RegExp(
  `(?:\\s+(?:(?!${SIGN})[\\p{P}\\p{S}])+)+\\s*$`,
  "u",
);
const ONE_MINUS = /^[^-−]*[-−]$/u;
const STARTS_NUMBER = new RegExp(`^(?:\\p{N}|${SYMBOL})`, "u");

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

/** Those of `said` that the text of the edit lacks. One that closes a pair
 * needs one that the edit opened (mirrors `marks_for` in overlay_edit.rs). */
export function marksFor(edited: string, said: string): string {
  const head = edited.trimEnd();
  const marks = marksLeft(head, said);
  // Text that was all deleted leaves no word for them to stand after.
  if (head === "" || endsIn(head, marks)) return "";
  const count = (mark: string) => head.split(mark).length - 1;
  return [...marks]
    .filter((mark) => {
      if (mark === '"') return count(mark) % 2 === 1;
      if (mark === "'" || mark === "\u2019") return hasOpenSingle(head, mark);
      const opener = PAIRS[mark];
      return opener === undefined || count(opener) > count(mark);
    })
    .join("");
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
  return { said: said.replace(PLAIN_END, ""), at };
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

/** The number in "$500", "-$500", "500 €" or "20%". */
const withoutSign = (number: string): string => {
  const minus = /^[-−]*/u.exec(number)?.[0] ?? "";
  return minus + number.slice(minus.length).replace(SIGN_AROUND, "");
};

/** `said` with its number as `now` has it, for one whose sign the edit added,
 * moved or took away: that stays as the edit has it. */
const withOwnSign = (said: string, now: string): string => {
  const sign = said.match(SIGN_FIRST)?.[0] ?? "";
  const own = said.slice(sign.length).match(SIGN_LAST)?.[0] ?? "";
  // "20°" is "20.5°C" once that was said.
  const heard = now.match(SIGN_LAST)?.[0] ?? "";
  const after = own.trim() === "\u00b0" && SCALE.test(heard) ? heard : own;
  const amount = withoutSign(now);
  const minus = amount.match(/^[-−]*/u)?.[0] ?? "";
  return `${minus}${sign.replace(/[-−]/gu, "")}${amount.slice(minus.length)}${after}`;
};

type Place = { said: string; at: number; index: number; wordBefore?: string };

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
    if (!wanted.every(({ key }, i) => all[k - count + i].key === key)) continue;
    if (numberWords(upTo(k)) > count) continue;
    if (k < all.length && numberWords(upTo(k + 1)) > count) continue;
    const last = lastWords(upTo(k), count);
    if (!last || withoutSign(last.said) !== withoutSign(then)) continue;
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

const keysOf = (text: string) => words(text).map(({ key }) => key);

/** Where in `text`, an edit of `old`, what follows the first `k` words of `old`
 * begins, unless two places are as likely. */
const certainPlace = (
  old: string[],
  k: number,
  text: string[],
): number | undefined => {
  const first = edits(old.slice(0, k), text);
  const last = edits(old.slice(k).reverse(), [...text].reverse()).reverse();
  const costs = first.map((cost, j) => cost + last[j]);
  const least = Math.min(...costs);
  const at = costs.indexOf(least);
  return costs.lastIndexOf(least) === at ? at : undefined;
};

/** Where `edited` still has `then`, the number it began at the end of. That is
 * the last one after the same word as in `before`, the same speech, when there
 * is one more of those than were said earlier; else the one that stands where
 * the number stood; else the last one, when there is one more of them. */
const keptNumber = (
  edited: string,
  then: string,
  before: string,
): Place | undefined => {
  const places = placesOf(edited, then).reverse();
  const all = words(before);
  const numberAt = all.length - numberWords(before);
  const wordBefore = all[numberAt - 1]?.key;
  const earlier = placesOf(
    before.slice(0, all[numberAt]?.start ?? before.length),
    then,
  );
  const afterSame = (list: Place[]) =>
    list.filter((place) => place.wordBefore === wordBefore);
  const same = afterSame(places);
  if (same.length > afterSame(earlier).length) return same[0];
  const stood = certainPlace(keysOf(before), numberAt, keysOf(edited));
  const there = places.find((place) => place.index === stood);
  const more = places.length > earlier.length || !/\p{N}/u.test(then);
  return there ?? (more ? places[0] : undefined);
};

// The rest of a number that was said on: "5" became "5/2", "5.50", "5%OFF" or
// "5kg". The ending of "5th" is no other number's.
const GOES_ON = new RegExp(
  `^(?:[.,:/\\u066b-]\\p{N}|\\s*${SIGN}\\p{L}|(?!(?:st|nd|rd|th|\\u00aa|\\u00ba)$)\\p{L}+$)`,
  "iu",
);
const WHOLE_NUMBER = /^[^\p{N}.,]*\p{N}[\p{N}\s]*$/u;
const LAST_PART = /[.,:/\u066b-]\p{N}+$/u;
const FIRST_SIGN = new RegExp(`\\s*${SIGN}`, "u");

/** `edited` with what `now` has after `then`, the same number, written on to the
 * whole number that the edit has in its place: "6/2" for a 5 that became "5/2"
 * (mirrors `went_on` in overlay_edit.rs). */
const wentOn = (edited: string, then: string, now: string): string => {
  const [before, amount] = [withoutSign(then), withoutSign(now)];
  const own = lastWords(edited, numberWords(edited));
  const number = own?.said.replace(SIGN_LAST, "") ?? "";
  // A part both have isn't the edit's: with "20.55", "21.5" for "20.5" is
  // "21.55".
  const part = LAST_PART.exec(before)?.[0] ?? "";
  const same = number.endsWith(part) ? part.length : 0;
  const start = before.slice(0, before.length - same);
  const whole = number.slice(0, number.length - same);
  const rest = amount.startsWith(start) ? amount.slice(start.length) : "";
  if (!own || !GOES_ON.test(rest) || !WHOLE_NUMBER.test(whole)) return edited;
  const head = edited.slice(0, own.at + whole.length);
  const after = edited.slice(own.at + number.length);
  // One sign is enough, the edit's: "21€" becomes "21.5€" with "20.5%".
  const sign = CLOSES_NUMBER.exec(after)?.[0] ?? "";
  const heard = FIRST_SIGN.exec(rest);
  if (!heard || (sign === "" && !HAS_SIGN.test(own.said)))
    return head + rest + after;
  const attached = rest.slice(heard.index + heard[0].length);
  const said = rest.slice(0, heard.index) + sign + attached;
  return head + said + after.slice(sign.length);
};

/** `edited` with the number the edit began at the end of as `before`, the same
 * speech in the newest preview, has it, wherever the edit left it: "20" is
 * "$20" once "dollars" was said, and "twenty" is "25" once "five" was. `marks`
 * lose the sign that is that number's ("20%", "500 €"). For a number the edit
 * changed, what was said on to it and the sign in `marks` stay when the edit
 * still ends in it, and go with it otherwise. `drawn` are the marks to show after the text as typed
 * (mirrors `settle_number` in overlay_edit.rs). */
export function settleNumber(
  edited: string,
  base: string,
  before: string,
  marks: string,
): { head: string; marks: string; drawn: string } {
  const settled = settle(
    folded(edited),
    folded(base),
    folded(before),
    folded(marks),
  );
  // "21°" is "21 °C" once that was said.
  const { head } = settled;
  const end = PLAIN_END.exec(head)?.[0] ?? "";
  const number = head.slice(0, head.length - end.length);
  const scaled =
    SCALE.test(settled.marks) && /\p{N}\s*\u00b0$/u.test(number)
      ? number.replace(/\s*\u00b0$/u, "") + end
      : head;
  return written({ ...settled, head: scaled });
}

const settle = (
  edited: string,
  base: string,
  before: string,
  marks: string,
): { head: string; marks: string; drawn: string } => {
  const now = lastNumber(before);
  const then = now && (lastNumber(base) ?? saidAs(base, before));
  const unsigned = now ? marks.replace(CLOSES_NUMBER, "") : marks;
  const kept =
    now && then && now !== then ? keptNumber(edited, then, before) : undefined;
  if (now && kept) {
    const { said, at } = kept;
    const start = edited.slice(0, at);
    const end = edited.slice(at + said.length);
    const amount =
      said !== then
        ? withOwnSign(said, now)
        : ENDS_IN_CURRENCY.test(start)
          ? withoutSign(now)
          : now;
    const asTyped = said === then && words(end).length === 0;
    return {
      head: `${start}${amount}${end}`,
      marks: unsigned,
      drawn: asTyped ? marks : unsigned,
    };
  }
  const longer = now && then ? wentOn(edited, then, now) : edited;
  // The rest only settles whose sign and whose rest it is, and compares every
  // word.
  if (unsigned === marks && longer === edited)
    return { head: edited, marks, drawn: marks };
  const numbers = (text: string) =>
    words(text).filter(({ key }) => /^\p{N}/u.test(key)).length;
  // Deleted with all that followed it, it leaves its sign to no other number.
  const [old, left] = [keysOf(before), keysOf(edited)];
  const numberAt = old.length - numberWords(before);
  const deleted = certainPlace(old, numberAt, left) === left.length;
  const endsInIt =
    !deleted && numberWords(edited) > 0 && numbers(edited) <= numbers(before);
  const following = endsInIt ? marks : unsigned;
  return {
    head: endsInIt ? longer : edited,
    marks: following,
    drawn: following,
  };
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
): { before: string; tail: string; marks: string; gap: string; guess: string } {
  return written(speechAfter(folded(base), folded(text)));
}

const speechAfter = (base: string, text: string) => {
  const start = tailStart(base, text);
  const before = text.slice(0, start);
  const tail = text.slice(start).trim();
  const space = /\s*$/u.exec(before)?.[0] ?? "";
  const breaks = space.replace(/[^\n]/gu, "");
  const usual = before.trim() === "" || space !== "" ? " " : "";
  const marks = afterWords(before);
  // A sign that is another one now ("°C" for "°"), or part of the word
  // ("20%OFF"), is not among the marks there were.
  const ended = afterWords(base);
  const sign = CLOSES_NUMBER.exec(ended)?.[0] ?? "";
  const seen = marks.startsWith(sign) ? ended : ended.slice(sign.length);
  const joint = tail === "" ? "" : (JOINT_END.exec(before)?.[1] ?? "");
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
  };
};

/** Whether `marks` have a sign that belongs to a number: "%", " €". */
export const hasSign = (marks: string): boolean => HAS_SIGN.test(marks);

/** `edited` without the mark of `newSpeech` that a joining symbol replaced. */
export function withoutGuess(edited: string, guess: string): string {
  const head = edited.trimEnd();
  return guess !== "" && head.endsWith(guess)
    ? head.slice(0, -guess.length)
    : edited;
}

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
