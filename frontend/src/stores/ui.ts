import { create } from "zustand";
import { persist } from "zustand/middleware";

/** Interface preferences kept in this browser. Server data never goes here (that is TanStack Query's job). */
type Ui = {
  /** The desktop sidebar shows icons only. */
  railCollapsed: boolean;
  toggleRail: () => void;
  theme: "light" | "dark";
  toggleTheme: () => void;
  /** Saved outlier filters, by user id, as [name, address query].
   *  shortcut: they stay in this browser, move them to the server when people ask for them on a second device. */
  feeds: Record<string, [string, string][]>;
  setFeeds: (user: string, feeds: [string, string][]) => void;
};

export const useUi = create<Ui>()(
  persist(
    (set) => ({
      railCollapsed: false,
      toggleRail: () => set((s) => ({ railCollapsed: !s.railCollapsed })),
      theme: "dark",
      toggleTheme: () => set((s) => ({ theme: s.theme === "dark" ? "light" : "dark" })),
      feeds: {},
      setFeeds: (user, feeds) => set((s) => ({ feeds: { ...s.feeds, [user]: feeds } })),
    }),
    {
      name: "optix.ui",
      // v1: navy and lime became the default look; the toggle still offers light.
      version: 1,
      migrate: (old) => ({ ...(old as Ui), theme: "dark" as const }),
    },
  ),
);
