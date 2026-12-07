import { create } from "zustand";

/** Whether the Report a Bug dialog is open. One dialog, opened from anywhere. */
interface BugReportStore {
  open: boolean;
  setOpen: (open: boolean) => void;
}

export const useBugReportStore = create<BugReportStore>((set) => ({
  open: false,
  setOpen: (open) => set({ open }),
}));
