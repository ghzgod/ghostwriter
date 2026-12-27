import { describe, expect, test } from "bun:test";
import {
  CATCH_UP_S,
  EDGE,
  FLUSH_MS,
  MIN_CPS,
  QUIET_SETTLE_MS,
  SETTLE_MS,
  WordPacer,
  inkOpacity,
  type PacerClock,
  type PacerHost,
  wordsOf,
  firstWordDue,
  firstWordWait,
} from "../overlay/wordPacer";

/** A clock that only moves when told to, with 16 ms frames. */
class SimClock implements PacerClock {
  t = 0;
  private next = 1;
  private frames = new Map<number, () => void>();
  now() {
    return this.t;
  }
  frame(cb: () => void) {
    const id = this.next++;
    this.frames.set(id, cb);
    return id;
  }
  cancel(id: number) {
    this.frames.delete(id);
  }
  get waiting() {
    return this.frames.size;
  }
  /** Runs frames for `ms`, calling `each` after every one. */
  run(ms: number, each: () => void = () => {}) {
    const end = this.t + ms;
    while (this.t < end) {
      this.t = Math.min(end, this.t + 16);
      const due = [...this.frames.values()];
      this.frames.clear();
      for (const cb of due) cb();
      each();
    }
  }
}

class Log implements PacerHost {
  words: string[] = [];
  swaps: [number, string][] = [];
  appendedAt: number[] = [];
  head = 0;
  reveals = 0;
  constructor(private clock: SimClock) {}
  append(word: string) {
    this.words.push(word);
    this.appendedAt.push(this.clock.t);
  }
  joined: number | null = null;
  join(index: number | null) {
    this.joined = index;
  }
  swap(index: number, word: string) {
    this.words[index] = word;
    this.swaps.push([index, word]);
  }
  inserts: [number, string][] = [];
  removes: number[] = [];
  insert(index: number, word: string) {
    this.words.splice(index, 0, word);
    this.inserts.push([index, word]);
  }
  remove(index: number) {
    this.words.splice(index, 1);
    this.removes.push(index);
  }
  truncate(length: number) {
    this.words.length = length;
  }
  set(words: string[]) {
    this.words = words.slice();
  }
  reveal(head: number) {
    this.head = head;
    this.reveals++;
  }
  clear() {
    this.words = [];
    this.head = 0;
  }
}

const setup = (reduced = false) => {
  const clock = new SimClock();
  const host = new Log(clock);
  const pacer = new WordPacer(clock, undefined, () => reduced);
  pacer.attach(host);
  return { clock, host, pacer };
};
const nums = (n: number, from = 0) =>
  Array.from({ length: n }, (_, i) => `w${from + i}`);
const charsOf = (words: string[]) => words.join(" ").length;

describe("WordPacer", () => {
  test("splits text on any whitespace", () => {
    expect(wordsOf("  a  b\tc\n")).toEqual(["a", "b", "c"]);
    expect(wordsOf("")).toEqual([]);
  });

  test("ink opacity eases from 0 at the head to 1 an edge behind it", () => {
    expect(inkOpacity(10, 10)).toBe(0);
    expect(inkOpacity(10, 12)).toBe(0);
    expect(inkOpacity(10 + EDGE, 10)).toBe(1);
    const mid = inkOpacity(10 + EDGE / 2, 10);
    expect(mid).toBeCloseTo(0.5, 5);
  });

  test("the trailing unsettled word is never shown", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["one", "two", "thr"], 0);
    clock.run(1000);
    expect(host.words).toEqual(["one", "two"]);
    expect(pacer.visible).toEqual(["one", "two"]);
  });

  test("settleTail lets the last word in after a pause, flowing", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["how", "you", "doing"], 0);
    clock.run(QUIET_SETTLE_MS);
    expect(host.words).toEqual(["how", "you"]);
    pacer.settleTail();
    expect(pacer.head).toBeLessThan(pacer.length);
    clock.run(1000);
    expect(host.words).toEqual(["how", "you", "doing"]);
    expect(pacer.head).toBe(pacer.length);
    expect(clock.waiting).toBe(0);
  });

  test("a word appears once a later word arrives", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["one", "tw"], 0);
    clock.run(500);
    expect(host.words).toEqual(["one"]);
    pacer.update(["one", "two", "thr"], 0);
    clock.run(500);
    expect(host.words).toEqual(["one", "two"]);
  });

  test("a word appears once two updates agree on it", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["one", "two"], 0);
    clock.run(500);
    expect(host.words).toEqual(["one"]);
    pacer.update(["one", "two"], 0);
    clock.run(500);
    expect(host.words).toEqual(["one", "two"]);
  });

  test("committed words settle without a later word", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["one", "two"], 2);
    clock.run(500);
    expect(host.words).toEqual(["one", "two"]);
  });

  test("a settled word waits SETTLE_MS before it enters the text", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["one", "two"], 2);
    clock.run(SETTLE_MS - 16);
    expect(host.words).toEqual([]);
    clock.run(32);
    expect(host.words.length).toBe(2);
    for (const at of host.appendedAt)
      expect(at).toBeGreaterThanOrEqual(SETTLE_MS);
  });

  test("no frame callback runs while idle", () => {
    const { clock, pacer } = setup();
    expect(clock.waiting).toBe(0);
    pacer.update(["one", "two"], 2);
    expect(clock.waiting).toBe(1);
    clock.run(3000);
    expect(clock.waiting).toBe(0);
    expect(pacer.head).toBe(pacer.length);
  });

  test("the head flows to the end of the text and never past it", () => {
    const { clock, host, pacer } = setup();
    pacer.update(nums(6), 6);
    let last = 0;
    clock.run(4000, () => {
      expect(host.head).toBeGreaterThanOrEqual(last);
      expect(host.head).toBeLessThanOrEqual(charsOf(nums(6)));
      last = host.head;
    });
    expect(host.head).toBe(charsOf(nums(6)));
  });

  test("a lone word flows at the minimum speed", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["alpha", "bravo"], 2);
    clock.run(SETTLE_MS + 16);
    const start = host.head;
    clock.run(160);
    // Slower than the catch-up speed would be for the whole backlog.
    expect(host.head - start).toBeLessThan(MIN_CPS * 0.5);
  });

  test("head speed never jumps between frames", () => {
    const { clock, pacer } = setup();
    pacer.update(nums(20), 20);
    let prev = 0;
    let worst = 0;
    clock.run(2500, () => {
      // The speed drops to zero once the head has arrived; that is not a jump.
      if (pacer.head < pacer.length) {
        worst = Math.max(worst, Math.abs(pacer.velocity - prev));
      }
      prev = pacer.velocity;
    });
    const wanted = charsOf(nums(20)) / CATCH_UP_S;
    // A frame moves the speed a small fraction of the way to what is wanted.
    expect(worst).toBeLessThan(wanted * 0.1);
  });

  test("after a burst of 20 words the head never races", () => {
    const { clock, host, pacer } = setup();
    pacer.update(nums(20), 20);
    let prev = 0;
    let most = 0;
    clock.run(2500, () => {
      most = Math.max(most, host.head - prev);
      prev = host.head;
    });
    expect(most).toBeLessThan(8);
    // At the pace of ordinary dictation a frame moves under 3 characters.
    const steady = setup();
    let step = 0;
    let before = 0;
    let words = nums(3);
    steady.pacer.update(words, 3);
    for (let i = 0; i < 10; i++) {
      words = nums(words.length + 1);
      steady.pacer.update(words, words.length);
      steady.clock.run(300, () => {
        step = Math.max(step, steady.host.head - before);
        before = steady.host.head;
      });
    }
    expect(step).toBeLessThan(3);
  });

  test("flushWithin(150) shows everything within 150 ms", () => {
    const { clock, host, pacer } = setup();
    const words = nums(30);
    pacer.update(words, 20);
    clock.run(200);
    expect(host.head).toBeLessThan(charsOf(words));
    pacer.flushWithin(FLUSH_MS);
    // The unsettled last word enters at once.
    expect(host.words).toEqual(words);
    clock.run(FLUSH_MS);
    expect(host.head).toBe(charsOf(words));
    expect(pacer.head).toBe(pacer.length);
    expect(clock.waiting).toBe(0);
  });

  test("flushNow shows everything at once", () => {
    const { host, pacer } = setup();
    const words = nums(30);
    pacer.update(words, 0);
    pacer.flushNow();
    expect(host.words).toEqual(words);
    expect(host.head).toBe(charsOf(words));
    expect(pacer.pending).toBe(0);
  });

  test("a changed word on screen is swapped in place", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["a", "b", "c"], 3);
    clock.run(2000);
    pacer.update(["a", "bb", "c"], 3);
    expect(host.swaps).toEqual([[1, "bb"]]);
    expect(host.words).toEqual(["a", "bb", "c"]);
    clock.run(2000);
    expect(host.head).toBe(charsOf(["a", "bb", "c"]));
  });

  test("a word the preview adds is inserted alone, the rest untouched", () => {
    const { clock, host, pacer } = setup();
    const said = nums(30);
    pacer.update(said, 30);
    clock.run(4000);
    const flowed = host.head;
    const revised = [...said.slice(0, 5), "and", ...said.slice(5)];
    pacer.update(revised, 31);
    expect(host.swaps).toEqual([]);
    expect(host.inserts).toEqual([[5, "and"]]);
    expect(host.words).toEqual(revised);
    // What had flowed in stays in; nothing after the new word fades again.
    expect(host.head).toBe(flowed + "and ".length);
  });

  test("a word the preview drops is removed alone, the rest untouched", () => {
    const { clock, host, pacer } = setup();
    const said = nums(30);
    pacer.update(said, 30);
    clock.run(4000);
    const revised = [...said.slice(0, 5), ...said.slice(6)];
    pacer.update(revised, 29);
    expect(host.swaps).toEqual([]);
    expect(host.removes).toEqual([5]);
    expect(host.words).toEqual(revised);
    expect(host.head).toBe(charsOf(revised));
  });

  test("a changed word that is not on screen yet is replaced in the queue", () => {
    const { clock, host, pacer } = setup();
    pacer.update(["a", "b", "c"], 3);
    clock.run(SETTLE_MS - 32);
    pacer.update(["a", "bb", "c"], 3);
    clock.run(1000);
    expect(host.swaps).toEqual([]);
    expect(host.words).toEqual(["a", "bb", "c"]);
  });

  test("a shorter preview truncates what is shown", () => {
    const { clock, host, pacer } = setup();
    pacer.update(nums(5), 5);
    clock.run(2000);
    expect(host.words.length).toBe(5);
    pacer.update(nums(2), 2);
    expect(host.words).toEqual(nums(2));
    expect(pacer.head).toBeLessThanOrEqual(pacer.length);
    clock.run(1000);
    expect(host.head).toBe(charsOf(nums(2)));
    expect(clock.waiting).toBe(0);
  });

  test("reduced motion shows settled words at once, with no flow", () => {
    const { clock, host, pacer } = setup(true);
    const words = nums(12);
    pacer.update(words, 12);
    clock.run(SETTLE_MS + 32);
    expect(host.words).toEqual(words);
    expect(host.head).toBe(charsOf(words));
  });

  test("a throttled frame does not burst", () => {
    const { clock, host, pacer } = setup();
    pacer.update(nums(20), 20);
    clock.run(SETTLE_MS + 16);
    const before = host.head;
    // One frame arrives a whole second late.
    clock.t += 1000;
    clock.run(16);
    // dt counts as 50 ms: at most the speed so far times that, plus a frame.
    expect(host.head - before).toBeLessThan(25);
  });

  test("a frame callback stays alive while the callback wants one", () => {
    const clock = new SimClock();
    let calls = 0;
    const pacer = new WordPacer(clock, () => ++calls < 5);
    pacer.attach(new Log(clock));
    pacer.follow();
    clock.run(500);
    expect(calls).toBe(5);
    expect(clock.waiting).toBe(0);
  });

  test("reset forgets everything", () => {
    const { clock, host, pacer } = setup();
    pacer.update(nums(5), 5);
    clock.run(2000);
    pacer.reset();
    expect(host.words).toEqual([]);
    expect(pacer.visible).toEqual([]);
    expect(pacer.head).toBe(0);
    pacer.update(["x", "y"], 2);
    clock.run(2000);
    expect(host.words).toEqual(["x", "y"]);
  });

  test("attaching catches the new host up", () => {
    const { clock, pacer } = setup();
    pacer.update(nums(4), 4);
    clock.run(2000);
    const fresh = new Log(clock);
    pacer.attach(fresh);
    expect(fresh.words).toEqual(nums(4));
  });
});

test("the first word's fade end survives a later word's revision", () => {
  // The head is at the end of the text, just past the first word.
  const easing = firstWordWait(["morning", "a"], 9, 9, false);
  const due = firstWordDue(0, 1000, easing);
  expect(due).toBe(1000 + easing!);
  // A longer second word carries the head past the first word at once.
  const revised = firstWordWait(["morning", "everyone"], 16, 16, false);
  expect(revised).toBe(0);
  expect(firstWordDue(due, 1010, revised)).toBe(due);
  expect(firstWordDue(due, 1010, easing)).toBe(due);
});

describe("two parts that meet without a space", () => {
  test("the host hears where, and hears again when it is attached", () => {
    const { host, pacer, clock } = setup();
    pacer.update(["今日は", "12"], 1, true);
    expect(host.joined).toBe(1);
    pacer.update(["今日は12", "red"], 1);
    expect(host.joined).toBeNull();
    pacer.update(["今日は", "12"], 1, true);
    const next = new Log(clock);
    pacer.attach(next);
    expect(next.joined).toBe(1);
  });
});
