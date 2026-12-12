import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

/** Canonical empty state: framed icon, title, concise description, optional action. */
export function EmptyState({
  icon: Icon,
  title,
  description,
  action,
  className,
}: {
  icon?: LucideIcon;
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex flex-col items-center justify-center rounded-xl border border-dashed border-hairline-strong bg-surface/60 px-6 py-14 text-center",
        className,
      )}
    >
      {Icon ? (
        <span className="flex size-11 items-center justify-center rounded-xl border border-border bg-background text-foreground shadow-[0_1px_2px_hsl(var(--shadow-color)/0.05)]">
          <Icon className="size-[1.125rem]" aria-hidden />
        </span>
      ) : null}
      <p className={cn("text-sm font-medium text-foreground", Icon && "mt-4")}>{title}</p>
      {description ? <p className="mt-1 max-w-sm text-sm leading-6 text-muted-foreground">{description}</p> : null}
      {action ? <div className="mt-5 flex flex-wrap justify-center gap-2">{action}</div> : null}
    </div>
  );
}
