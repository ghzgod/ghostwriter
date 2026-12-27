// Paces the Live panel's text. The backend sends the whole text of each
// preview, in bursts: a slow decode, then a flood of words. The pacer lets a
// word into the text once it has settled (the model has heard a later word, or
// two previews agree on it), then flows it in letter by letter. A reveal head
// chases the end of the text; its speed follows the backlog through a low-pass
// filter, so it speeds up and slows down gradually and never ticks. Letters
// near the head are part way faded in, so the text reads as flowing ink.
//
// One frame callback runs while characters or settle timers wait, and none
// otherwise. The logic holds no DOM and reads time only through `PacerClock`,
// so tests drive it with a simulated clock.

/** What the pacer does to the screen. */
export interface PacerHost {
  /** Add one more word after the last, hidden until the head reaches it. */
  append(word: string): void;
  /** Replace the word at `index` in place. */
  swap(index: number, word: string): void;
  /** Add `word` before the word at `index`. */
  insert(index: number, word: string): void;
  /** Drop the word at `index`; the later words close up. */
  remove(index: number): void;
  /** Drop every word from `length` on. */
  truncate(length: number): void;
  /** The word at `index` follows the one before it with no space; with null,
   * every word has one. */
  join(index: number | null): void;
  /** Replace everything with `words`, fully visible, with no animation. */
  set(words: string[]): void;
  /**
   * The head is at character `head` of the text (words joined by one space).
   * Letters within `edge` characters behind it are part way faded in; a head
   * at the end of the text leaves everything visible.
   */
  reveal(head: number, edge: number): void;
  clear(): void;
}

export interface PacerClock {
  /** Milliseconds, monotonic. */
  now(): number;
  /** Calls `cb` before the next paint; returns an id for `cancel`. */
  frame(cb: () => void): number;
  cancel(id: number): void;
}

/** A word must hold steady this long before it enters the text. */
export const SETTLE_MS = 100;
/** Slowest speed of the reveal head while any text waits, in characters/s. */
export const MIN_CPS = 22;
/** The backlog is worked off in about this long, in seconds. */
export const CATCH_UP_S = 0.3;
/** How quickly the head's speed follows the wanted speed, in seconds. */
export const VEL_TAU_S = 0.18;
/** Width of the soft edge, in characters. */
export const EDGE = 7;
/** A throttled frame is treated as this long at most, so it does not burst. */
export const MAX_DT_S = 0.05;
/**
 * With no newer preview for this long, the unsettled last word enters the
 * text: the speaker paused, so no later word or agreeing preview will come to
 * settle it. Previews arrive up to about a second apart mid-sentence (a slow
 * decode), so a shorter wait would show half-heard words.
 */
export const QUIET_SETTLE_MS = 1000;
/** The end of a dictation shows what is left within this long. */
export const FLUSH_MS = 150;
/** Leaves room for the frame that notices the flush is due. */
const FLUSH_FRAME_MS = 20;

export function clamp(value: number, low: number, high: number) {
  return Math.min(high, Math.max(low, value));
}

/** Splits text into the words the pacer works with. */
export function wordsOf(text: string): string[] {
  return text.split(/\s+/).filter(Boolean);
}

/** How long the last letters take to ease in once the head has arrived. */
export const REST_FADE_MS = 180;

/** `.wt.swap` in RecordingOverlay.css: a swapped or inserted word fades in. */
export const SWAP_FADE_MS = 120;

/**
 * How long until a word that took its place `age` ms ago has faded in. As with
 * the rest fade, it starts with the next frame.
 */
export function swapFadeWait(age: number, reducedMotion: boolean): number {
  return reducedMotion ? 0 : Math.max(0, SWAP_FADE_MS + MAX_DT_S * 1000 - age);
}

/**
 * When the first word's last letters have eased in, 0 while that is unknown.
 * Kept from the first time it is known: a revision of a later word can carry
 * the head past the first word while its letters are still fading.
 */
export const firstWordDue = (
  due: number,
  now: number,
  wait: number | null,
): number => (due === 0 && wait ? now + wait : due);

/**
 * How long until the first word has finished appearing: 0 when it has, a wait
 * while its last letters ease in, null while the head is still on its way.
 */
export function firstWordWait(
  words: readonly string[],
  head: number,
  length: number,
  reducedMotion: boolean,
): number | null {
  if (words.length === 0) return null;
  if (head >= words[0].length - 1 + EDGE) return 0;
  if (head < length) return null;
  // The ease starts with the next frame, so it ends that much later.
  return reducedMotion ? 0 : REST_FADE_MS + MAX_DT_S * 1000;
}

/** Opacity of the letter at `index` when the head is at `head`. */
export function inkOpacity(head: number, index: number, edge = EDGE) {
  const t = clamp((head - index) / edge, 0, 1);
  return t * t * (3 - 2 * t);
}

/**
 * Most words a preview may add to the text in one go and still have them
 * placed where they belong; later new words wait their turn at the end.
 */
export const MAX_SHIFT = 4;

/** Index pairs (in `a`, in `b`) of a longest run of words both share in order. */
function sharedWords(a: string[], b: string[]): [number, number][] {
  const n = a.length;
  const m = b.length;
  const len = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      len[i][j] =
        a[i] === b[j]
          ? len[i + 1][j + 1] + 1
          : Math.max(len[i + 1][j], len[i][j + 1]);
    }
  }
  const pairs: [number, number][] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      pairs.push([i, j]);
      i++;
      j++;
    } else if (len[i + 1][j] >= len[i][j + 1]) {
      i++;
    } else {
      j++;
    }
  }
  return pairs;
}

interface Waiting {
  text: string;
  /** When the word has settled and may enter the text. */
  due: number;
}

export class WordPacer {
  private host: PacerHost | null = null;
  /** The words in the text. */
  private shown: string[] = [];
  /** Settled words that wait out their settle delay. */
  private queue: Waiting[] = [];
  /** The newest preview's words, and the one before it. */
  private latest: string[] = [];
  private previous: string[] | null = null;
  /** Characters in the text, words joined by one space. */
  private chars = 0;
  private headPos = 0;
  private vel = 0;
  private joined: number | null = null;
  private lastT = 0;
  private flushDeadline: number | null = null;
  private frameId = 0;
  private looping = false;
  private wantsFrame = false;

  constructor(
    private readonly clock: PacerClock,
    /**
     * Called after the text changed and on every frame of the loop, with the
     * seconds since the last one (0 outside a frame). Returns true while it
     * still needs frames, such as an eased scroll that has not arrived.
     */
    private readonly onChange: (dt: number) => boolean | void = () => {},
    private readonly reducedMotion: () => boolean = () => false,
  ) {}

  /** Words waiting to enter the text. */
  get pending() {
    return this.queue.length;
  }

  /** The words in the text, for tests. */
  get visible(): readonly string[] {
    return this.shown;
  }

  /** Characters in the text. */
  get length() {
    return this.chars;
  }

  /** How far the reveal has flowed, in characters. */
  get head() {
    return this.headPos;
  }

  /** The head's speed, in characters per second. */
  get velocity() {
    return this.vel;
  }

  /** Where the words are drawn; `null` while nothing draws them. */
  attach(host: PacerHost | null) {
    this.host = host;
    if (!host) {
      // Nothing to pace for: catch the state up.
      this.flushNow();
      return;
    }
    host.join(this.joined);
    host.set(this.shown);
    this.headPos = this.chars;
    this.vel = 0;
    this.schedule();
  }

  /**
   * The newest preview's whole text, as words. The first `committedCount`
   * are final. A word is settled when it is committed, when a later word has
   * been heard, or when the previous preview spelled it the same; only settled
   * words enter the text. With `unspaced` the final part and the rest meet with
   * no space, as in a script written without them.
   */
  update(target: string[], committedCount: number, unspaced = false) {
    const now = this.clock.now();
    this.joined = unspaced ? committedCount : null;
    this.host?.join(this.joined);
    const previous = this.previous;
    this.previous = target.slice();
    this.latest = target.slice();

    if (!this.host) {
      this.shown = target.slice();
      this.queue = [];
      this.recount();
      this.headPos = this.chars;
      return;
    }
    const before = this.chars;
    const edited = this.reconcile(target);
    // A queued word that changed is replaced before it ever shows.
    for (let j = 0; j < this.queue.length; j++) {
      const index = this.shown.length + j;
      if (index >= target.length) {
        this.queue.length = j;
        break;
      }
      this.queue[j].text = target[index];
    }
    const settled = (i: number) =>
      i < committedCount ||
      i < target.length - 1 ||
      (previous !== null && previous[i] === target[i]);
    for (
      let i = this.shown.length + this.queue.length;
      i < target.length && settled(i);
      i++
    ) {
      this.queue.push({ text: target[i], due: now + SETTLE_MS });
    }
    if (edited >= 0) {
      this.recount();
      // Text that had flowed in stays in: an edit before the head moves the
      // head with the letters after it, so they don't fade in a second time.
      const editStart = this.startOf(edited);
      this.headPos =
        this.headPos > editStart
          ? clamp(this.headPos + this.chars - before, editStart, this.chars)
          : Math.min(this.headPos, this.chars);
      this.host.reveal(this.headPos, EDGE);
      this.notify(0);
    }
    this.schedule();
  }

  /**
   * Brings the words on screen in line with `target`, changing only what
   * differs: the two are matched on the words they share in order, a word
   * the preview respelled is swapped where it stands, and one it added or
   * dropped is inserted or removed alone, so the words after it don't
   * change. New words past the end are left for the queue. Returns the
   * index of the first word changed, or -1.
   */
  private reconcile(target: string[]): number {
    const host = this.host!;
    const shown = this.shown;
    let first = 0;
    while (
      first < shown.length &&
      first < target.length &&
      shown[first] === target[first]
    ) {
      first++;
    }
    if (first === shown.length) return -1;
    const old = shown.slice(first);
    const fresh = target.slice(
      first,
      Math.min(target.length, shown.length + MAX_SHIFT),
    );
    const next = shown.slice(0, first);
    let oi = 0;
    let fi = 0;
    const place = (oldEnd: number, freshEnd: number) => {
      const words = fresh.slice(fi, freshEnd);
      const dropped = oldEnd - oi;
      const both = Math.min(dropped, words.length);
      for (let k = 0; k < both; k++) {
        host.swap(next.length, words[k]);
        next.push(words[k]);
      }
      for (let k = both; k < dropped; k++) host.remove(next.length);
      for (let k = both; k < words.length; k++) {
        host.insert(next.length, words[k]);
        next.push(words[k]);
      }
    };
    for (const [o, f] of sharedWords(old, fresh)) {
      place(o, f);
      next.push(old[o]);
      oi = o + 1;
      fi = f + 1;
    }
    // After the last shared word, the rest of the old text is respelled in
    // place, as far as the new text reaches; anything beyond is dropped.
    place(old.length, Math.min(fresh.length, fi + old.length - oi));
    this.shown = next;
    return first;
  }

  /** Where the word at `index` starts in the text, in characters. */
  private startOf(index: number) {
    let at = 0;
    for (let i = 0; i < index && i < this.shown.length; i++) {
      at += this.shown[i].length + 1;
    }
    return at;
  }

  /** Shows everything, the unsettled last word too, within `ms`. */
  flushWithin(ms: number = FLUSH_MS) {
    if (!this.host) {
      this.flushNow();
      return;
    }
    this.settleAll();
    if (this.headPos >= this.chars) {
      this.flushDeadline = null;
      this.host.reveal(this.headPos, EDGE);
      return;
    }
    this.flushDeadline = this.clock.now() + ms;
    this.schedule();
  }

  /**
   * Lets the unsettled last word in, flowing like any other: the preview went
   * quiet, so nothing will come to settle it.
   */
  settleTail() {
    if (!this.host) {
      this.flushNow();
      return;
    }
    this.settleAll();
    this.schedule();
  }

  /** Shows everything, now. */
  flushNow() {
    this.settleAll();
    this.stop();
    this.headPos = this.chars;
    this.host?.reveal(this.headPos, EDGE);
    this.notify(0);
    this.schedule();
  }

  /** Forgets every word: a new dictation. */
  reset() {
    this.stop();
    this.queue = [];
    this.shown = [];
    this.latest = [];
    this.previous = null;
    this.chars = 0;
    this.headPos = 0;
    this.vel = 0;
    this.host?.clear();
  }

  /** Brings the scroll callback a frame, e.g. after the layout changed. */
  follow() {
    this.notify(0);
    this.schedule();
  }

  /** Moves every word of the latest preview into the text. */
  private settleAll() {
    for (let i = this.shown.length + this.queue.length; ; i++) {
      if (i >= this.latest.length) break;
      this.queue.push({ text: this.latest[i], due: 0 });
    }
    this.drain(Infinity);
  }

  /** Moves the queued words that are due into the text. */
  private drain(now: number) {
    let added = false;
    while (this.queue.length && this.queue[0].due <= now) {
      const { text } = this.queue.shift()!;
      this.shown.push(text);
      this.host?.append(text);
      this.chars += text.length + (this.shown.length > 1 ? 1 : 0);
      added = true;
    }
    return added;
  }

  private recount() {
    let total = 0;
    for (const word of this.shown) total += word.length;
    this.chars = total + Math.max(0, this.shown.length - 1);
  }

  private notify(dt: number) {
    this.wantsFrame = this.onChange(dt) === true;
  }

  private active() {
    return (
      this.queue.length > 0 || this.headPos < this.chars || this.wantsFrame
    );
  }

  private stop() {
    if (this.frameId) this.clock.cancel(this.frameId);
    this.frameId = 0;
    this.looping = false;
    this.flushDeadline = null;
    this.vel = 0;
    this.wantsFrame = false;
  }

  private schedule() {
    if (this.frameId || !this.active()) return;
    if (!this.looping) {
      this.looping = true;
      this.lastT = this.clock.now();
    }
    this.frameId = this.clock.frame(() => {
      this.frameId = 0;
      this.step(this.clock.now());
    });
  }

  private step(now: number) {
    const elapsed = Math.max(0, now - this.lastT);
    this.lastT = now;
    // After a stall (a throttled frame, a long task) do not burst to catch up.
    const dt = Math.min(elapsed / 1000, MAX_DT_S);
    const added = this.drain(now);

    const before = this.headPos;
    if (this.reducedMotion()) {
      this.headPos = this.chars;
      this.vel = 0;
    } else if (this.flushDeadline !== null) {
      const left = this.flushDeadline - FLUSH_FRAME_MS - now;
      this.headPos =
        left <= 0
          ? this.chars
          : this.headPos +
            (this.chars - this.headPos) * Math.min(1, elapsed / left);
      this.vel = dt > 0 ? (this.headPos - before) / dt : 0;
    } else if (this.headPos < this.chars) {
      // The head chases the end of the text. Its speed follows the backlog
      // through a low-pass filter instead of stepping.
      const backlog = this.chars - this.headPos;
      const want = backlog > 0.05 ? Math.max(MIN_CPS, backlog / CATCH_UP_S) : 0;
      this.vel += (want - this.vel) * (1 - Math.exp(-dt / VEL_TAU_S));
      this.headPos = Math.min(this.chars, this.headPos + this.vel * dt);
    } else {
      this.vel = 0;
    }
    if (this.chars - this.headPos < 0.01) this.headPos = this.chars;

    if (added || this.headPos !== before) {
      this.host?.reveal(this.headPos, EDGE);
    }
    this.notify(dt);
    if (this.active()) {
      this.schedule();
    } else {
      this.stop();
    }
  }
}

/**
 * Draws the pacer's words into `el`: one `.w` span per word, holding a `.wt`
 * span of one `.ch` span per letter, then the space. The text reads the same
 * as the words joined by spaces, but for the one `join` names. No space is left
 * after the last word, so the text is as wide as the edit it can turn into.
 */
export function domHost(
  el: HTMLElement,
  reducedMotion: () => boolean,
): PacerHost {
  interface Entry {
    el: HTMLElement;
    wt: HTMLElement;
    text: string;
    space: Text;
    chars: HTMLElement[];
    ops: number[];
    /** Index of the first letter in the whole text. */
    start: number;
    len: number;
  }
  const entries: Entry[] = [];
  let lastHead = 0;
  // Words before this one are fully visible and are not touched again.
  let done = 0;

  const letters = (entry: Entry, text: string, head: number) => {
    const wt = document.createElement("span");
    wt.className = "wt";
    entry.text = text;
    entry.chars = [];
    entry.ops = [];
    for (let k = 0; k < text.length; k++) {
      const ch = document.createElement("span");
      ch.className = "ch";
      ch.textContent = text[k];
      const o = inkOpacity(head, entry.start + k);
      if (o < 1) ch.style.opacity = String(o);
      entry.chars.push(ch);
      entry.ops.push(o);
      wt.append(ch);
    }
    entry.len = text.length;
    return wt;
  };
  const make = (text: string, start: number, head: number): Entry => {
    const w = document.createElement("span");
    w.className = "w";
    const space = document.createTextNode(" ");
    const entry: Entry = {
      el: w,
      wt: w,
      text,
      space,
      chars: [],
      ops: [],
      start,
      len: 0,
    };
    entry.wt = letters(entry, text, head);
    w.append(entry.wt, space);
    return entry;
  };
  const startOf = (i: number) =>
    i === 0 ? 0 : entries[i - 1].start + entries[i - 1].len + 1;
  const total = () => {
    const last = entries[entries.length - 1];
    return last ? last.start + last.len : 0;
  };
  /** The letter at `index` in the whole text (the word's last one when
      `index` is the space after it), and whether it ends its word. */
  const charAt = (index: number) => {
    for (let i = entries.length - 1; i >= 0; i--) {
      const e = entries[i];
      if (e.start > index) continue;
      const k = Math.min(index - e.start, e.len - 1);
      return { ch: e.chars[k], wordEnd: k === e.len - 1 };
    }
    return undefined;
  };

  // The end-of-line caret (the element after `el`) stands at the ink's edge.
  // Left at the end of the text, it would sit past the letters that haven't
  // faded in yet, with a gap before it that reads as words gone missing. A
  // transform moves it there without moving any text.
  let caretShift = { x: 0, y: 0 };
  const placeCaret = () => {
    const caret = el.nextElementSibling;
    if (!(caret instanceof HTMLElement) || !caret.classList.contains("scaret"))
      return;
    const end = total();
    // The caret leads the ink: it follows the last letter with any ink, so
    // no letter ever shows past it. Once the head reaches the end every
    // letter eases to full.
    const shown = lastHead >= end ? end : Math.max(0, Math.ceil(lastHead));
    const lastEntry = entries[entries.length - 1];
    const last = lastEntry?.chars[lastEntry.len - 1];
    if (shown >= end || !last) {
      if (caretShift.x || caretShift.y) caret.style.transform = "";
      caretShift = { x: 0, y: 0 };
      return;
    }
    // Screen distances to the caret's own pixels, while the panel pops in
    // at a scale.
    const block = el.parentElement;
    const scale =
      block && block.offsetWidth > 0
        ? block.getBoundingClientRect().width / block.offsetWidth
        : 1;
    const rtl = getComputedStyle(el).direction === "rtl";
    const b = last.getBoundingClientRect();
    const c = caret.getBoundingClientRect();
    // Where the caret would stand untransformed: after the last word. Inside a
    // word it stands just after the letter.
    const natural = (rtl ? c.right : c.left) - caretShift.x * scale;
    const afterWord = rtl ? b.left - natural : natural - b.right;
    const inWord =
      parseFloat(getComputedStyle(caret).marginInlineStart) * scale;
    const target =
      shown > 0
        ? charAt(shown - 1)
        : { ch: entries[0].chars[0], wordEnd: false };
    if (!target?.ch) return;
    const r = target.ch.getBoundingClientRect();
    let x: number;
    if (shown > 0) {
      const gap = target.wordEnd ? afterWord : inWord;
      x = rtl ? r.left - gap : r.right + gap;
    } else {
      x = rtl ? r.right : r.left;
    }
    caretShift = { x: (x - natural) / scale, y: (r.top - b.top) / scale };
    caret.style.transform = `translate(${caretShift.x}px, ${caretShift.y}px)`;
  };
  // The text also moves with no new ink, when the panel widens, wraps or
  // opens. This runs after that layout and before the frame is painted.
  const layout = new ResizeObserver(() => {
    if (el.isConnected) placeCaret();
    else layout.disconnect();
  });
  for (const box of [el.parentElement, el.closest(".scard")]) {
    if (box) layout.observe(box);
  }
  // The text on screen reads letter for letter like the text a click edits.
  let joined: number | null = null;
  const respace = () => {
    entries.forEach((entry, i) => {
      const gap = i + 1 === joined || i + 1 === entries.length ? "" : " ";
      if (entry.space.data !== gap) entry.space.data = gap;
    });
  };
  /** After a word changed length, the later words start elsewhere. */
  const restart = (from: number) => {
    for (let i = from; i < entries.length; i++) {
      const e = entries[i];
      e.start = startOf(i);
      e.chars.forEach((ch, k) => {
        const o = inkOpacity(lastHead, e.start + k);
        if (o !== e.ops[k]) {
          ch.style.opacity = String(o);
          e.ops[k] = o;
        }
      });
    }
  };

  return {
    join(index) {
      if (index === joined) return;
      joined = index;
      respace();
      placeCaret();
    },
    append(text) {
      const entry = make(text, startOf(entries.length), lastHead);
      entries.push(entry);
      el.append(entry.el);
      respace();
      placeCaret();
    },
    swap(index, text) {
      const entry = entries[index];
      if (!entry) return;
      const old = entry.wt;
      const next = letters(entry, text, lastHead);
      next.classList.add("swap");
      entry.wt = next;
      // The old spelling stays over the new one while it fades out, so the
      // two cross-fade where the word stands.
      if (!reducedMotion()) {
        old.className = "wold";
        old.setAttribute("aria-hidden", "true");
        old.addEventListener("animationend", () => old.remove(), {
          once: true,
        });
        entry.el.querySelectorAll(".wold").forEach((stale) => {
          if (stale !== old) stale.remove();
        });
      } else {
        old.remove();
      }
      entry.el.insertBefore(next, entry.space);
      restart(index + 1);
      respace();
      done = Math.min(done, index);
      placeCaret();
    },
    insert(index, text) {
      const entry = make(text, startOf(index), lastHead);
      // A word the preview added fades in where it stands, as a respelled
      // word does.
      entry.wt.classList.add("swap");
      const after = entries[index];
      if (after) el.insertBefore(entry.el, after.el);
      else el.append(entry.el);
      entries.splice(index, 0, entry);
      restart(index + 1);
      respace();
      done = Math.min(done, index);
      placeCaret();
    },
    remove(index) {
      const [entry] = entries.splice(index, 1);
      if (!entry) return;
      entry.el.remove();
      restart(index);
      respace();
      done = Math.min(done, index);
      placeCaret();
    },
    truncate(length) {
      while (entries.length > length) entries.pop()?.el.remove();
      respace();
      done = Math.min(done, entries.length);
      placeCaret();
    },
    set(words) {
      entries.length = 0;
      const frag = document.createDocumentFragment();
      for (const text of words) {
        const entry = make(text, startOf(entries.length), Infinity);
        entries.push(entry);
        frag.append(entry.el);
      }
      el.replaceChildren(frag);
      respace();
      done = entries.length;
      lastHead = total();
      placeCaret();
    },
    reveal(head, edge) {
      lastHead = head;
      const rest = head >= total();
      let contiguous = true;
      for (let i = done; i < entries.length; i++) {
        const e = entries[i];
        if (!rest && e.start >= head) break;
        let all = true;
        for (let k = 0; k < e.chars.length; k++) {
          const o = rest ? 1 : inkOpacity(head, e.start + k, edge);
          if (o < 1) all = false;
          if (o === e.ops[k]) continue;
          const ch = e.chars[k];
          // The last letters ease to full once the head has arrived.
          if (rest && !reducedMotion()) {
            ch.style.transition = `opacity ${REST_FADE_MS}ms ease-out`;
          }
          ch.style.opacity = String(o);
          e.ops[k] = o;
        }
        if (all && contiguous) done = i + 1;
        else contiguous = false;
      }
      placeCaret();
    },
    clear() {
      entries.length = 0;
      done = 0;
      lastHead = 0;
      el.replaceChildren();
      placeCaret();
    },
  };
}

/**
 * How long a frame may be late before a timer runs the step instead. A
 * WebView can stop painting frames for a window it thinks nobody looks at
 * (the Ghost Bar never takes focus), and the text must not stop flowing.
 * At the longest step a frame may take, the timer keeps the full speed.
 */
export const FRAME_FALLBACK_MS = MAX_DT_S * 1000;

/**
 * The browser's clock. Each frame request also sets a timer; whichever comes
 * first runs the callback, once. `onLate` hears each time the timer won.
 */
export function makeRealClock(onLate?: () => void): PacerClock {
  let nextId = 1;
  const pending = new Map<number, { raf: number; timer: number }>();
  const drop = (id: number) => {
    const p = pending.get(id);
    if (!p) return false;
    pending.delete(id);
    cancelAnimationFrame(p.raf);
    clearTimeout(p.timer);
    return true;
  };
  return {
    now: () => performance.now(),
    frame(cb) {
      const id = nextId++;
      pending.set(id, {
        raf: requestAnimationFrame(() => {
          if (drop(id)) cb();
        }),
        timer: window.setTimeout(() => {
          if (!drop(id)) return;
          onLate?.();
          cb();
        }, FRAME_FALLBACK_MS),
      });
      return id;
    },
    cancel: (id) => void drop(id),
  };
}

export const realClock: PacerClock = makeRealClock();
