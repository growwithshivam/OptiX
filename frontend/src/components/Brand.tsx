import { useId } from "react";
import { NavLink } from "react-router-dom";

/** The X mark from the favicon, drawn in the brand lime. */
export function Mark() {
  const id = useId();
  return (
    <svg aria-hidden="true" viewBox="0 0 32 32" className="size-8 shrink-0 lg:size-9">
      <defs>
        <linearGradient id={`${id}a`} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#e3f294" />
          <stop offset="1" stopColor="#b9cc4a" />
        </linearGradient>
        <linearGradient id={`${id}b`} x1="1" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#8b93a7" />
          <stop offset="1" stopColor="#d9e982" />
        </linearGradient>
      </defs>
      <path d="M7 6l18 20" stroke={`url(#${id}a)`} strokeWidth="6" strokeLinecap="round" fill="none" />
      <path d="M25 6L7 26" stroke={`url(#${id}b)`} strokeWidth="6" strokeLinecap="round" fill="none" />
    </svg>
  );
}

export function Brand({ collapsed = false, tagline = false }: { collapsed?: boolean; tagline?: boolean }) {
  return (
    <NavLink to="/" aria-label="Opti X home" className="flex shrink-0 items-center gap-2.5">
      <Mark />
      <span className={collapsed ? "hidden" : "block max-[359px]:sr-only"}>
        <span className="block font-display text-lg leading-tight font-bold tracking-tight whitespace-nowrap lg:text-[22px]">
          Opti <span className="text-highlight">X</span>
        </span>
        {tagline && <span className="block text-xs text-ink/80">Agentic SaaS Platform</span>}
      </span>
    </NavLink>
  );
}
