import Link from "next/link";
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

/**
 * Dashboard tables: hairline frame, raised header row, hairline row dividers, row hover.
 * Wide tables scroll inside their frame so the page itself never scrolls sideways.
 */
export function DataTable({
  children,
  className,
  tableClassName,
  label,
}: {
  children: ReactNode;
  className?: string;
  tableClassName?: string;
  label?: string;
}) {
  return (
    <div
      className={cn(
        "overflow-hidden rounded-xl border border-border bg-surface shadow-[0_1px_2px_hsl(var(--shadow-color)/0.04)]",
        className,
      )}
    >
      <div className="overflow-x-auto">
        <table className={cn("w-full border-collapse text-sm", tableClassName)} aria-label={label}>
          {children}
        </table>
      </div>
    </div>
  );
}

export function DataHead({ children }: { children: ReactNode }) {
  return (
    <thead className="bg-raised text-[0.8125rem] text-muted-foreground">
      <tr className="border-b border-border">{children}</tr>
    </thead>
  );
}

export function TH({
  children,
  className,
  align = "left",
}: {
  children?: ReactNode;
  className?: string;
  align?: "left" | "right";
}) {
  return (
    <th
      scope="col"
      className={cn(
        "h-10 px-4 font-medium whitespace-nowrap",
        align === "right" ? "text-right" : "text-left",
        className,
      )}
    >
      {children}
    </th>
  );
}

export function DataBody({ children }: { children: ReactNode }) {
  return <tbody className="[&>tr:last-child]:border-0">{children}</tbody>;
}

/** A row. Give the primary cell a `RowLink` to make the whole row clickable. */
export function TR({ children, className }: { children: ReactNode; className?: string }) {
  return <tr className={cn("relative border-b border-border transition-colors hover:bg-raised", className)}>{children}</tr>;
}

export function TD({
  children,
  className,
  align = "left",
  meta = false,
}: {
  children?: ReactNode;
  className?: string;
  align?: "left" | "right";
  /** Right-aligned timestamps and counts in Geist Mono with tabular numerals. */
  meta?: boolean;
}) {
  return (
    <td
      className={cn(
        "px-4 py-3 align-middle",
        align === "right" && "text-right",
        meta && "font-mono text-[0.8125rem] whitespace-nowrap text-muted-foreground tabular-nums",
        className,
      )}
    >
      {children}
    </td>
  );
}

/** Link whose hit area covers the whole row. */
export function RowLink({ href, children, className }: { href: string; children: ReactNode; className?: string }) {
  return (
    <Link
      href={href}
      className={cn(
        "font-medium text-foreground outline-none after:absolute after:inset-0 focus-visible:after:outline-2 focus-visible:after:-outline-offset-2 focus-visible:after:outline-ring",
        className,
      )}
    >
      {children}
    </Link>
  );
}

/** Buttons inside a clickable row must sit above the row link. */
export function RowActions({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("relative z-10 flex items-center justify-end gap-1", className)}>{children}</div>;
}
