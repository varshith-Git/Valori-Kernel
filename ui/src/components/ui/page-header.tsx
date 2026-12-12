import { ArrowLeft } from "lucide-react";
import Link from "next/link";
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

/**
 * Canonical page header: title, one-line description/subtitle, optional back link,
 * primary actions on the right, and optional flush children (e.g. secondary tabs).
 */
export function PageHeader({
  title,
  subtitle,
  description,
  actions,
  back,
  children,
  band = false,
  className,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  back?: { href: string; label: string };
  children?: ReactNode;
  /** Full-bleed header band with container-page inner wrapper (used by AppShell). */
  band?: boolean;
  className?: string;
}) {
  const desc = description ?? subtitle;

  if (band) {
    return (
      <div className={cn("border-b border-border bg-background", className)}>
        <div
          className={cn(
            "container-page flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between",
            children ? "pt-8 pb-5 md:pt-10" : "py-8 md:py-10",
          )}
        >
          <div className="min-w-0">
            {back ? (
              <Link
                href={back.href}
                className="mb-2 inline-flex max-w-full items-center gap-1 text-[0.8125rem] text-muted-foreground transition-colors hover:text-foreground"
              >
                <ArrowLeft className="size-3.5 shrink-0" aria-hidden />
                <span className="truncate">{back.label}</span>
              </Link>
            ) : null}
            <h1 className="font-display text-[1.75rem] leading-[1.1] font-semibold tracking-[-0.03em] text-foreground md:text-[2.125rem]">
              {title}
            </h1>
            {desc ? (
              <p
                className={cn(
                  "mt-1.5 text-sm leading-6 text-muted-foreground",
                  typeof desc === "string" && "max-w-2xl",
                )}
              >
                {desc}
              </p>
            ) : null}
          </div>
          {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
        </div>
        {children ? <div className="container-page">{children}</div> : null}
      </div>
    );
  }

  return (
    <div className={cn("mb-6 border-b border-border pb-5", className)}>
      <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
        <div className="min-w-0">
          {back ? (
            <Link
              href={back.href}
              className="mb-2 inline-flex max-w-full items-center gap-1 text-[0.8125rem] text-muted-foreground transition-colors hover:text-foreground"
            >
              <ArrowLeft className="size-3.5 shrink-0" aria-hidden />
              <span className="truncate">{back.label}</span>
            </Link>
          ) : null}
          <h1 className="font-display text-[1.625rem] leading-[1.15] font-semibold tracking-[-0.028em] text-foreground md:text-[1.875rem]">
            {title}
          </h1>
          {desc ? (
            <p
              className={cn(
                "mt-1.5 text-sm leading-6 text-muted-foreground",
                typeof desc === "string" && "max-w-2xl",
              )}
            >
              {desc}
            </p>
          ) : null}
        </div>
        {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
      </div>
      {children ? <div className="mt-4">{children}</div> : null}
    </div>
  );
}

/** Content area under a PageHeader, in the shared 1200px container. */
export function PageBody({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div
      className={cn(
        "container-page w-full flex-1 py-8 animate-in fade-in-0 slide-in-from-bottom-1 duration-300 ease-out motion-reduce:animate-none",
        className,
      )}
    >
      {children}
    </div>
  );
}
