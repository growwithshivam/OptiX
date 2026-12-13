import { DropdownMenu as Menu } from "radix-ui";
import type { ComponentProps } from "react";
import { cn } from "../../lib/utils";

/** shadcn-style menu on Radix: arrow keys, Escape, focus return and outside click come from the primitive. */
export const DropdownMenu = Menu.Root;
export const DropdownMenuTrigger = Menu.Trigger;

export function DropdownMenuContent({ className, ...props }: ComponentProps<typeof Menu.Content>) {
  return (
    <Menu.Portal>
      <Menu.Content align="end" sideOffset={8} className={cn("panel menu-in z-50 w-72 space-y-1 p-2 shadow-lg", className)} {...props} />
    </Menu.Portal>
  );
}

export function DropdownMenuItem({ className, ...props }: ComponentProps<typeof Menu.Item>) {
  return <Menu.Item className={cn("block cursor-pointer rounded-md px-3 py-2 outline-none data-[highlighted]:bg-raise", className)} {...props} />;
}
