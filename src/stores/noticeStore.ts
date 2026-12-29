import { create } from "zustand";
import {
  commands,
  events,
  type Notice,
  type NoticeLevel,
  type NoticeSource,
} from "@/bindings";

/** `done`: something a click did, not a failure. Never kept in the footer. */
export type LocalLevel = NoticeLevel | "done";

/** A message from the frontend, so the backend doesn't hold it. */
export interface LocalNotice {
  id: string;
  level: LocalLevel;
  title: string;
  detail?: string;
  /** When it happened, in Unix seconds. */
  at: number;
  action?: { label: string; onClick: () => void };
  /** Waits in the footer after its toast, like a backend notice. */
  kept: boolean;
}

export interface NotifyOptions {
  title: string;
  detail?: string;
  level?: LocalLevel;
  action?: LocalNotice["action"];
  /**
   * Keeps the notice in the footer until it's dismissed or cleared with this
   * key. Without one it's a click's result, and ends with its toast.
   */
  key?: string;
}

// The one place the frontend handles notices. A new one pops up as a toast.
// Dismissing it ends it; otherwise the toast times out and a kept notice waits
// in the footer, which can open the full list.
interface NoticeStore {
  // Mirrors the backend's active notices, newest first.
  notices: Notice[];
  // Newest first.
  local: LocalNotice[];
  // What's popped up right now: a notice's source, or a local notice's id.
  toasts: string[];
  panelOpen: boolean;
  // Decides where the card sits: there's no footer during onboarding.
  footerShown: boolean;
  // Setup's own line about the model is on screen, and says if a load failed.
  modelLineShown: boolean;
  initialized: boolean;
  initialize: () => Promise<void>;
  notify: (options: NotifyOptions) => void;
  openPanel: () => void;
  /** Takes everything off screen. Kept notices wait in the footer. */
  hide: () => void;
  /** Ends a backend notice: here, in the tray and in the footer. */
  dismiss: (notice: Notice) => void;
  clearLocal: (id: string) => void;
  setFooterShown: (shown: boolean) => void;
  setModelLineShown: (shown: boolean) => void;
}

// Drops toasts whose notice has ended, and closes the panel once it's empty.
const prune = (
  state: Pick<NoticeStore, "notices" | "local" | "toasts" | "panelOpen">,
) => ({
  ...state,
  toasts: state.toasts.filter(
    (id) =>
      state.local.some((notice) => notice.id === id) ||
      state.notices.some((notice) => notice.source === id),
  ),
  panelOpen: state.panelOpen && state.notices.length + state.local.length > 0,
});

const isModelLoad = ({ source, code }: Notice) =>
  source === "model" && code === "ModelLoadFailed";

export const useNoticeStore = create<NoticeStore>()((set, get) => ({
  notices: [],
  local: [],
  toasts: [],
  panelOpen: false,
  footerShown: false,
  modelLineShown: false,
  initialized: false,

  initialize: async () => {
    if (get().initialized) return;
    set({ initialized: true });

    // Listen first so nothing is missed. An event then outranks the snapshot,
    // which may have been read before it.
    let changed = false;
    await events.noticesChanged.listen(({ payload: { notices, raised } }) => {
      changed = true;
      set(({ toasts, panelOpen, local, modelLineShown }) => {
        // The open panel, or setup's line, is already showing it.
        const isShown =
          panelOpen || (modelLineShown && !!raised && isModelLoad(raised));
        const popped: NoticeSource[] =
          raised && !isShown ? [raised.source] : [];
        return prune({
          notices,
          local,
          toasts: [...new Set([...toasts, ...popped])],
          panelOpen,
        });
      });
    });
    const notices = await commands.getActiveNotices();
    // One raised before the window listened pops up like any other.
    if (!changed)
      set(({ toasts, panelOpen, modelLineShown }) => {
        const popped = notices
          .filter((notice) => !(modelLineShown && isModelLoad(notice)))
          .map(({ source }) => source);
        return {
          notices,
          toasts: panelOpen ? toasts : [...new Set([...toasts, ...popped])],
        };
      });
  },

  notify: ({ title, detail, level = "error", action, key }) =>
    set(({ local, toasts, panelOpen }) => {
      // The same failure twice is one row.
      const id = key ?? `${title}|${detail ?? ""}`;
      return {
        local: [
          {
            id,
            level,
            title,
            detail,
            at: Math.floor(Date.now() / 1000),
            action,
            kept: key !== undefined,
          },
          ...local.filter((notice) => notice.id !== id),
        ],
        toasts: panelOpen ? toasts : [...new Set([...toasts, id])],
      };
    }),

  openPanel: () => set({ panelOpen: true, toasts: [] }),

  hide: () =>
    set(({ local }) => ({
      panelOpen: false,
      toasts: [],
      local: local.filter((notice) => notice.kept),
    })),

  dismiss: (notice) => {
    commands.dismissNotice(notice.source, notice.code);
  },

  clearLocal: (id) =>
    set((state) =>
      prune({
        ...state,
        local: state.local.filter((notice) => notice.id !== id),
      }),
    ),

  setFooterShown: (footerShown) => set({ footerShown }),

  setModelLineShown: (modelLineShown) =>
    set(({ toasts, notices }) => ({
      modelLineShown,
      toasts:
        modelLineShown && notices.some(isModelLoad)
          ? toasts.filter((id) => id !== "model")
          : toasts,
    })),
}));

/** Shows a message from the frontend. It's the app's only toast. */
export const notify = (options: NotifyOptions) =>
  useNoticeStore.getState().notify(options);
