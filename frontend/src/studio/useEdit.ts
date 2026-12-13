import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { studio, type StudioProjectDetail } from "../api/studio";
import type { Composition } from "./model";

type Change = (c: Composition) => Composition;
export type SaveState = "saved" | "dirty" | "saving" | "failed" | "conflict";

/** The open edit: undo and redo, and saving by itself shortly after each change. */
export function useEdit(p: StudioProjectDetail) {
  const qc = useQueryClient();
  const [h, setH] = useState({ past: [] as Composition[], now: p.composition, future: [] as Composition[], tag: "", at: 0 });
  const [state, setState] = useState<SaveState>("saved");
  const live = useRef({ rev: p.rev, saved: p.composition, now: p.composition, busy: undefined as Promise<void> | undefined });

  /** One step for undo. Changes with the same `tag` in quick succession (a slider, a drag) are one step. */
  const change = useCallback((fn: Change, tag = "") => {
    const at = Date.now();
    setH((s) => {
      const now = fn(s.now);
      if (now === s.now) return s;
      const same = tag !== "" && tag === s.tag && at - s.at < 1000;
      return { past: same ? s.past : [...s.past.slice(-99), s.now], now, future: [], tag, at };
    });
  }, []);
  /** A change the app makes, such as new captions arriving. Undo keeps it. */
  const apply = useCallback((fn: Change) => setH((s) => ({ ...s, past: s.past.map(fn), now: fn(s.now), future: s.future.map(fn) })), []);
  const undo = useCallback(() => setH((s) => (s.past.length ? { past: s.past.slice(0, -1), now: s.past.at(-1)!, future: [s.now, ...s.future], tag: "", at: 0 } : s)), []);
  const redo = useCallback(() => setH((s) => (s.future.length ? { past: [...s.past, s.now], now: s.future[0], future: s.future.slice(1), tag: "", at: 0 } : s)), []);

  /** Save now if needed. Resolves to the saved revision. */
  const flush = useCallback(async (): Promise<number> => {
    const l = live.current;
    while (l.busy) await l.busy.catch(() => undefined);
    if (l.now === l.saved) return l.rev;
    const sent = l.now;
    setState("saving");
    l.busy = studio
      .save(p.id, sent, l.rev)
      .then(
        ({ rev }) => {
          l.rev = rev;
          l.saved = sent;
          setState(l.now === sent ? "saved" : "dirty");
          qc.setQueryData<StudioProjectDetail>(["studio", "project", p.id], (d) => d && { ...d, rev, composition: sent });
        },
        (e) => {
          setState(e instanceof ApiError && e.status === 409 ? "conflict" : "failed");
          throw e;
        },
      )
      .finally(() => (l.busy = undefined));
    await l.busy;
    return l.rev;
  }, [p.id, qc]);

  useEffect(() => {
    const l = live.current;
    l.now = h.now;
    if (h.now === l.saved || state === "conflict" || state === "saving") return;
    const t = setTimeout(() => void flush().catch(() => undefined), state === "failed" ? 5000 : 800);
    return () => clearTimeout(t);
  }, [h.now, state, flush]);

  useEffect(() => {
    const guard = (e: BeforeUnloadEvent) => {
      if (live.current.now !== live.current.saved) e.preventDefault();
    };
    addEventListener("beforeunload", guard);
    return () => {
      removeEventListener("beforeunload", guard);
      void flush()
        .catch(() => undefined)
        .then(() => qc.invalidateQueries({ queryKey: ["studio", "projects"] }));
    };
  }, [flush, qc]);

  /** Someone saved this project elsewhere: take that version, or save this one over it. */
  const resolve = async (mine: boolean) => {
    const theirs = await studio.project(p.id);
    live.current.rev = theirs.rev;
    if (!mine) {
      live.current.saved = live.current.now = theirs.composition;
      setH({ past: [], now: theirs.composition, future: [], tag: "", at: 0 });
    }
    setState(mine ? "dirty" : "saved");
  };
  return { c: h.now, change, apply, undo, redo, canUndo: h.past.length > 0, canRedo: h.future.length > 0, state, flush, resolve };
}
export type Edit = ReturnType<typeof useEdit>;
