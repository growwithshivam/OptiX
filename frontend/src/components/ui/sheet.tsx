import { Dialog } from "radix-ui";
import { useState, type ComponentProps } from "react";
import { useLocation } from "react-router-dom";
import { cn } from "../../lib/utils";

/**
 * A panel that slides over the page: the phone menu and the phone search.
 * Radix traps focus, closes on Escape and outside press, and returns focus to the trigger.
 */
export const Sheet = Dialog.Root;
export const SheetTrigger = Dialog.Trigger;
export const SheetClose = Dialog.Close;

export function SheetContent({ title, className, children, ...props }: ComponentProps<typeof Dialog.Content> & { title: string }) {
  return (
    <Dialog.Portal>
      <Dialog.Overlay className="fixed inset-0 z-40 bg-rail/70" />
      <Dialog.Content aria-describedby={undefined} className={cn("menu-in fixed z-50 flex flex-col", className)} {...props}>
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
