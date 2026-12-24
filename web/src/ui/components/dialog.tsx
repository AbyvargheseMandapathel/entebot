import * as D from "@radix-ui/react-dialog";
import { X, type Icon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { cn } from "../cn";
import { Button } from "./button";

/** A centred modal with a blurred backdrop and a soft pop-in. Portals into #react-root so styles apply. */
export function Dialog({ open, onOpenChange, title, description, icon: I, children, className }: {
  open: boolean; onOpenChange: (o: boolean) => void; title: string; description?: string; icon?: Icon; children: ReactNode; className?: string;
}) {
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal container={document.getElementById("react-root")}>
        <D.Overlay className="fixed inset-0 z-50 bg-black/50 backdrop-blur-[3px] data-[state=open]:animate-fade-in data-[state=closed]:animate-fade-out" />
        <D.Content
          aria-describedby={undefined}
          className={cn(
            "fixed left-1/2 top-1/2 z-50 flex max-h-[84vh] w-[min(680px,92vw)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-[20px] border border-hair bg-card shadow-pop outline-none",
            "data-[state=open]:animate-pop-in data-[state=closed]:animate-pop-out",
            className,
          )}
        >
          <div className="flex flex-none items-start gap-3.5 border-b border-hair py-4 pl-6 pr-4">
            {I && <I size={26} weight="duotone" className="mt-px flex-none text-gold" />}
            <div className="min-w-0 flex-1">
              <D.Title className="m-0 text-[18px] font-semibold leading-7 tracking-tight">{title}</D.Title>
              {description && <D.Description className="m-0 text-[13.5px] leading-5 text-ink2">{description}</D.Description>}
            </div>
            <D.Close asChild><Button variant="ghost" size="icon" aria-label="Close" className="size-8 text-ink2 hover:text-ink"><X size={18} /></Button></D.Close>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden">{children}</div>
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
