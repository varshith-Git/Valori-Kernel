"use client";

import { CircleAlert, Lock } from "lucide-react";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

/** Inline alert for a failed query, with an optional retry button. */
export function ErrorState({
  error,
  onRetry,
  forbidden = false,
  className,
}: {
  error: unknown;
  onRetry?: () => void;
  forbidden?: boolean;
  className?: string;
}) {
  const isForbidden =
    forbidden ||
    (typeof error === "object" && error !== null && "status" in error && (error as { status?: number }).status === 403);
  const message =
    typeof error === "string" ? error : error instanceof Error ? error.message : "Something went wrong.";

  return (
    <div
      role="alert"
      className={cn(
        "flex flex-col gap-3 rounded-xl border px-4 py-3 text-sm sm:flex-row sm:items-center",
        isForbidden ? "border-border bg-surface" : "border-danger/30 bg-danger-soft",
        className,
      )}
    >
      <div className="flex min-w-0 flex-1 items-start gap-3">
        {isForbidden ? (
          <Lock className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden />
        ) : (
          <CircleAlert className="mt-0.5 size-4 shrink-0 text-danger" aria-hidden />
        )}
        <div className="min-w-0">
          <p className="font-medium text-foreground">
            {isForbidden ? "You don't have access to this" : "Couldn't load this"}
          </p>
          <p className="mt-0.5 text-muted-foreground [overflow-wrap:anywhere]">{message}</p>
        </div>
      </div>
      {onRetry && !isForbidden ? (
        <Button variant="outline" size="sm" className="self-start sm:self-center" onClick={onRetry}>
          Retry
        </Button>
      ) : null}
    </div>
  );
}
