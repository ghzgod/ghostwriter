// Key handling for the Ask When Unsure pop-up, as a pure function so it can be
// tested without a DOM. The input is always focused, so every key arrives here.

export interface KeyContext {
  /** How many guess rows there are (0 to 3). */
  guessCount: number;
  /** The row currently highlighted. */
  highlighted: number;
  /** What is typed in the input right now. */
  typed: string;
  /** Whether the clip can be replayed. */
  canReplay: boolean;
}

export type KeyEffect =
  | { kind: "guess"; index: number }
  | { kind: "typed"; text: string }
  | { kind: "keep" }
  | { kind: "replay" };

export interface KeyResult {
  /** The row to highlight after this key. */
  highlighted: number;
  /** What the key does, if it does anything beyond moving the highlight. */
  effect: KeyEffect | null;
  /** Whether the key must not reach the input. */
  preventDefault: boolean;
}

export interface KeyInput {
  key: string;
  isComposing?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
}

export function handleKey(ctx: KeyContext, input: KeyInput): KeyResult {
  const stay: KeyResult = {
    highlighted: ctx.highlighted,
    effect: null,
    preventDefault: false,
  };
  // An input method is mid-composition: its keys are not ours.
  if (input.isComposing) return stay;
  if (input.ctrlKey || input.metaKey || input.altKey) return stay;

  const empty = ctx.typed.trim() === "";
  const last = ctx.guessCount - 1;

  switch (input.key) {
    case "Escape":
      return { ...stay, effect: { kind: "keep" }, preventDefault: true };
    case "ArrowDown":
      return {
        ...stay,
        highlighted: ctx.guessCount ? Math.min(ctx.highlighted + 1, last) : 0,
        preventDefault: true,
      };
    case "ArrowUp":
      return {
        ...stay,
        highlighted: ctx.guessCount ? Math.max(ctx.highlighted - 1, 0) : 0,
        preventDefault: true,
      };
    case "Enter": {
      if (!empty) {
        return {
          ...stay,
          effect: { kind: "typed", text: ctx.typed.trim() },
          preventDefault: true,
        };
      }
      if (ctx.guessCount > 0) {
        return {
          ...stay,
          effect: { kind: "guess", index: ctx.highlighted },
          preventDefault: true,
        };
      }
      // Nothing typed and nothing to pick: keep what was heard.
      return { ...stay, effect: { kind: "keep" }, preventDefault: true };
    }
    case " ": {
      // A space only means "replay" while nothing is typed; once the input has
      // text it is part of the text.
      if (ctx.typed === "") {
        return {
          ...stay,
          effect: ctx.canReplay ? { kind: "replay" } : null,
          preventDefault: true,
        };
      }
      return stay;
    }
    default: {
      if (/^[1-3]$/.test(input.key) && ctx.typed === "") {
        const index = Number(input.key) - 1;
        if (index < ctx.guessCount) {
          return {
            ...stay,
            highlighted: index,
            effect: { kind: "guess", index },
            preventDefault: true,
          };
        }
      }
      return stay;
    }
  }
}
