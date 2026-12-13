import type { ReactNode } from "react";

export function Switch({ label, on, set }: { label: ReactNode; on: boolean; set: (v: boolean) => void }) {
  return (
    <label className="relative flex min-h-9 cursor-pointer items-center justify-between gap-3 text-sm">
      {label}
      <input type="checkbox" role="switch" className="peer sr-only" checked={on} onChange={(e) => set(e.target.checked)} />
      <span
        aria-hidden="true"
        className="relative h-6 w-11 shrink-0 rounded-full bg-control transition-colors peer-checked:bg-action peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-focus after:absolute after:top-1 after:left-1 after:size-4 after:rounded-full after:bg-surface after:transition-transform after:ease-out peer-checked:after:translate-x-5"
      />
    </label>
  );
}
