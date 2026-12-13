import { Dialog } from "radix-ui";
import { useState, type ComponentProps } from "react";
import { useLocation } from "react-router-dom";
import { cn } from "../../lib/utils";

/**
 * A panel over the page. With `side` it slides in from that edge; without, it covers the screen and fades in.
 * Radix traps focus, closes on Escape and outside press, and returns focus to the trigger.
 */
export const Sheet = Dialog.Root;
export const SheetTrigger = Dialog.Trigger;
export const SheetClose = Dialog.Close;

export function SheetContent({ title, side, className, children, ...props }: ComponentProps<typeof Dialog.Content> & { title: string; side?: "left" | "right" }) {
  return (
    <Dialog.Portal>
      <Dialog.Overlay className="veil fixed inset-0 z-40 bg-rail/70" />
      <Dialog.Content data-side={side} aria-describedby={undefined} className={cn("sheet fixed z-50 flex flex-col", className)} {...props}>
        <Dialog.Title className="sr-only">{title}</Dialog.Title>
        {children}
      </Dialog.Content>
    </Dialog.Portal>
  );
}

/** Open state that belongs to the current page, so following a link inside the sheet closes it. */
export function useOpenHere() {
  const { pathname } = useLocation();
  const [openAt, setOpenAt] = useState<string | null>(null);
  return [openAt === pathname, (open: boolean) => setOpenAt(open ? pathname : null)] as const;
}
