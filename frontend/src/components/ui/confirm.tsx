import { AlertDialog } from "radix-ui";
import type { ReactNode } from "react";

/**
 * Asks before an action that is hard to undo. Wrap the button that starts it:
 * the action runs only from the dialog. From a menu, control it with `open` instead. Focus is trapped and returns to the button (Radix).
 */
export function Confirm({
  title,
  body,
  action,
  onConfirm,
  children,
  open,
  onOpenChange,
}: {
  title: string;
  body: string;
  action: string;
  onConfirm: () => void;
  children?: ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <AlertDialog.Root open={open} onOpenChange={onOpenChange}>
      {children && <AlertDialog.Trigger asChild>{children}</AlertDialog.Trigger>}
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="veil fixed inset-0 z-40 bg-rail/70" />
        <AlertDialog.Content className="panel modal fixed top-1/2 left-1/2 z-50 w-[min(92vw,26rem)] -translate-x-1/2 -translate-y-1/2 space-y-3 p-5 wrap-anywhere shadow-lg">
          <AlertDialog.Title className="text-lg font-semibold">{title}</AlertDialog.Title>
          <AlertDialog.Description className="hint">{body}</AlertDialog.Description>
          <div className="flex flex-wrap justify-end gap-2 pt-2">
            <AlertDialog.Cancel className="btn-secondary">Keep it</AlertDialog.Cancel>
            <AlertDialog.Action className="btn-danger" onClick={onConfirm}>
              {action}
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
