import type { ReactNode } from "react";
import * as React from "react";

import { cn } from "@/lib/utils";

/** Canonical "label above a metric" hairline panel with tabular numerals. */
export function MetricCard({
  label,
  value,
  hint,
  className,
  ...props
}: {
  label: string;
  value: ReactNode;
  hint?: string;
  className?: string;
} & React.ComponentProps<"div">) {
  return (
    <div
      className={cn(
        "rounded-xl border border-border bg-surface p-4 shadow-[0_1px_2px_hsl(var(--shadow-color)/0.04)]",
        className,
      )}
      {...props}
    >
      <span className="block text-xs font-medium text-muted-foreground">{label}</span>
      <span className="mt-1.5 block font-mono text-2xl font-semibold tracking-tight text-foreground tabular-nums">
        {value}
      </span>
      {hint ? <span className="mt-1 block text-xs text-muted-foreground">{hint}</span> : null}
    </div>
  );
}
