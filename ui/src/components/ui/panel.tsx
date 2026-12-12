import * as React from "react";

import { cn } from "@/lib/utils";

/** Hairline panel for cards and table frames. */
export function Panel({ children, className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      className={cn(
        "rounded-xl border border-border bg-surface shadow-[0_1px_2px_hsl(var(--shadow-color)/0.04)]",
        className,
      )}
      {...props}
    >
      {children}
    </div>
  );
}
