import { cn } from "@/lib/utils";

/**
 * Crisp 32-unit vector mark for Valori:
 * an open orbit ring, a central core, and an orbiting node.
 * Scales cleanly at any DPI in both light and dark themes.
 */
export const MARK = {
  ring: "M26.833 14.09A11 11 0 1 1 17.91 5.167",
  core: { cx: 16, cy: 16, r: 4.5 },
  node: { cx: 23.778, cy: 8.222, r: 3 },
} as const;

type MarkProps = {
  className?: string;
  title?: string;
  /** Orbit the outer ring once when a parent `.group` is hovered. */
  animated?: boolean;
  /** Orbit continuously for loading states. */
  spinning?: boolean;
};

export function ValoriMark({ className, title, animated = false, spinning = false }: MarkProps) {
  return (
    <svg
      viewBox="0 0 32 32"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={cn("size-6 shrink-0", className)}
      role={title ? "img" : undefined}
      aria-hidden={title ? undefined : true}
      aria-label={title}
    >
      <g
        className={cn(
          "origin-center [transform-box:view-box]",
          animated &&
            "transition-transform duration-[900ms] ease-[cubic-bezier(0.65,0,0.35,1)] group-hover:rotate-[360deg] motion-reduce:transition-none",
          spinning && "animate-[spin_2.4s_cubic-bezier(0.65,0,0.35,1)_infinite] motion-reduce:animate-none",
        )}
      >
        <path d={MARK.ring} stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
        <circle {...MARK.node} fill="currentColor" />
      </g>
      <circle {...MARK.core} fill="currentColor" />
    </svg>
  );
}

/** Vector mark plus wordmark. */
export function Logo({ className }: { className?: string }) {
  return (
    <span className={cn("group flex items-center gap-2 text-foreground", className)}>
      <ValoriMark className="size-[1.375rem]" animated />
      <span className="font-display text-[1.0625rem] leading-none font-semibold tracking-[-0.03em]">
        Valori
      </span>
    </span>
  );
}
