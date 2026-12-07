import { osType } from "@/lib/utils/os";
import {
  prefersReducedMotion,
  type ViewTransition,
  type WithViewTransitions,
} from "@/lib/utils/motion";

/**
 * Hands out view transitions for one kind of screen change, one in flight at
 * a time. Linux stays off them: WebKitGTK crashes when it enters accelerated
 * compositing with the DMABUF renderer disabled (main.rs).
 */
export class TransitionLane {
  private current: ViewTransition | null = null;

  private static api(): WithViewTransitions {
    return document as WithViewTransitions;
  }

  get available(): boolean {
    return (
      osType() !== "linux" &&
      typeof TransitionLane.api().startViewTransition === "function" &&
      !prefersReducedMotion()
    );
  }

  cancel(): void {
    this.current?.skipTransition();
  }

  /** `settled` only fires if no newer transition replaced this one. */
  run(mutate: () => void, settled: () => void): void {
    const doc = TransitionLane.api();
    if (typeof doc.startViewTransition !== "function") {
      mutate();
      return;
    }
    const mine = doc.startViewTransition(mutate);
    this.current = mine;
    mine.ready.catch(() => undefined);
    void mine.finished.finally(() => {
      if (this.current !== mine) return;
      this.current = null;
      settled();
    });
  }
}
