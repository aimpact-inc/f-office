import type { ComponentProps } from "react";
import { ContextMenu as MenuPrimitive } from "radix-ui";
import { MENU_ITEM, MENU_PANEL, MENU_SEPARATOR } from "./menu-style.js";
import { cn } from "./utils.js";
import { themeAttribute } from "../theme.js";
import { usePortalTheme } from "./portal-theme.js";

const ContextMenu = MenuPrimitive.Root;
const ContextMenuTrigger = MenuPrimitive.Trigger;

function ContextMenuContent({
  className,
  ...props
}: ComponentProps<typeof MenuPrimitive.Content>) {
  const theme = usePortalTheme();
  return (
    <MenuPrimitive.Portal>
      <MenuPrimitive.Content
        data-slot="context-menu-content"
        data-f-office-theme={themeAttribute(theme)}
        className={cn(MENU_PANEL, className)}
        {...props}
      />
    </MenuPrimitive.Portal>
  );
}

function ContextMenuItem({
  className,
  ...props
}: ComponentProps<typeof MenuPrimitive.Item>) {
  return (
    <MenuPrimitive.Item
      data-slot="context-menu-item"
      className={cn(MENU_ITEM, className)}
      {...props}
    />
  );
}

function ContextMenuSeparator({
  className,
  ...props
}: ComponentProps<typeof MenuPrimitive.Separator>) {
  return (
    <MenuPrimitive.Separator
      data-slot="context-menu-separator"
      className={cn(MENU_SEPARATOR, className)}
      {...props}
    />
  );
}

export {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
};
