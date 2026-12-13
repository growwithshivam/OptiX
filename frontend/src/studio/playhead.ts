import { create } from "zustand";

/** Where the finished video is, in ms. `jump` counts moves made by a person, which the player follows. */
export const usePlayhead = create(() => ({ at: 0, playing: false, jump: 0 }));
export const seek = (at: number) => usePlayhead.setState((s) => ({ at: Math.max(0, Math.round(at)), jump: s.jump + 1 }));
export const toggle = () => usePlayhead.setState((s) => ({ playing: !s.playing, jump: s.jump + 1 }));
