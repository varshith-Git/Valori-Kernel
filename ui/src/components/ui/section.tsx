import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

/** Titled block inside a page. Settings subpages use `size="lg"`. */
export function Section({
  title,
  description,
  actions,
  children,
  className,
  size = "default",
  id,
}: {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
  className?: string;
  size?: "default" | "lg";
  id?: string;
}) {
  return (
    <section className={className} aria-labelledby={id}>
      <div
        className={cn(
          "flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between",
          size === "lg" ? "mb-6" : "mb-4",
        )}
      >
        <div className="min-w-0">
          <h2
            id={id}
            className={cn(
              "font-display leading-snug font-semibold text-foreground",
              size === "lg" ? "text-[1.375rem] tracking-[-0.025em]" : "text-base tracking-[-0.02em]",
            )}
          >
            {title}
          </h2>
          {description ? <p className="mt-1 max-w-2xl text-sm leading-6 text-muted-foreground">{description}</p> : null}
        </div>
        {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
      </div>
      {children}
    </section>
  );
}
