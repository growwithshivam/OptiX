import { useSyncExternalStore } from "react";

/** The creator you are working as. "" means all creators. Kept across reloads. */
const KEY = "contentos.creator";
const listeners = new Set<() => void>();

export function setCreator(id: string) {
  if (id) localStorage.setItem(KEY, id);
  else localStorage.removeItem(KEY);
  listeners.forEach((l) => l());
}

export function useCreatorId(): string {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => localStorage.getItem(KEY) ?? "",
  );
}
