import { cva, type VariantProps } from "class-variance-authority";
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

const dotVariants = cva("inline-block size-2 shrink-0 rounded-full", {
  variants: {
    tone: {
      success: "bg-success",
      warning: "bg-warning",
      error: "bg-danger",
      info: "bg-signal",
      neutral: "bg-subtle",
    },
  },
  defaultVariants: { tone: "neutral" },
});

const pillVariants = cva(
  "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium whitespace-nowrap",
  {
    variants: {
      tone: {
        success: "border-success/25 bg-success-soft text-success",
        warning: "border-warning/25 bg-warning-soft text-warning",
        error: "border-danger/25 bg-danger-soft text-danger",
        info: "border-signal/25 bg-signal-soft text-signal-ink",
        neutral: "border-border bg-raised text-muted-foreground",
      },
    },
    defaultVariants: { tone: "neutral" },
  },
);

export function StatusDot({
  tone,
  pulse,
  className,
}: VariantProps<typeof dotVariants> & { pulse?: boolean; className?: string }) {
  return <span className={cn(dotVariants({ tone }), pulse && "animate-pulse", className)} aria-hidden />;
}

export interface StatusBadgeProps extends VariantProps<typeof pillVariants> {
  children: ReactNode;
  /** Pulse the dot — for transient states like "starting" or "connecting". */
  pulse?: boolean;
  className?: string;
}

export function StatusBadge({ tone, pulse, children, className }: StatusBadgeProps) {
  return (
    <span className={cn(pillVariants({ tone }), className)}>
      <StatusDot tone={tone} pulse={pulse} />
      {children}
    </span>
  );
}
