"use client";

import { useEffect, useMemo, useState } from "react";
import { useRouter } from "next/navigation";
import {
  Activity,
  Archive,
  BarChart2,
  HelpCircle,
  Home,
  Layers,
  Network,
  Rocket,
  ScrollText,
  Search,
  Settings,
  ShieldCheck,
  SquareTerminal,
} from "lucide-react";

import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { useCluster } from "@/lib/hooks/useCluster";
import { useProjectManifest } from "@/lib/hooks/useProjectManifest";
import { cn } from "@/lib/utils";

type PaletteEntry = {
  id: string;
  label: string;
  hint?: string;
  group: "Pages" | "Projects" | "Actions";
  icon: React.ComponentType<{ className?: string }>;
  onSelect: () => void;
};

export function CommandPalette({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const router = useRouter();
  const { isStandalone } = useCluster();
  const { projects } = useProjectManifest();
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);

  useEffect(() => {
    if (!open) {
      setQuery("");
      setActiveIndex(0);
    }
  }, [open]);

  const entries = useMemo<PaletteEntry[]>(() => {
    const go = (href: string) => () => {
      onOpenChange(false);
      router.push(href);
    };

    const pages: PaletteEntry[] = [
      { id: "page-home", label: "Workspace", hint: "/", group: "Pages", icon: Home, onSelect: go("/") },
      { id: "page-projects", label: "Projects", hint: "/projects", group: "Pages", icon: Layers, onSelect: go("/projects") },
      ...(!isStandalone
        ? [{ id: "page-cluster", label: "Cluster", hint: "/cluster", group: "Pages" as const, icon: Network, onSelect: go("/cluster") }]
        : []),
      { id: "page-operations", label: "Operations", hint: "/operations", group: "Pages", icon: Activity, onSelect: go("/operations") },
      { id: "page-metrics", label: "Metrics", hint: "/metrics", group: "Pages", icon: BarChart2, onSelect: go("/metrics") },
      { id: "page-proof", label: "Proof", hint: "/proof", group: "Pages", icon: ShieldCheck, onSelect: go("/proof") },
      { id: "page-audit", label: "Audit Trail", hint: "/audit", group: "Pages", icon: ScrollText, onSelect: go("/audit") },
      { id: "page-launch", label: "Launch", hint: "/launch", group: "Pages", icon: Rocket, onSelect: go("/launch") },
      { id: "page-playground", label: "Playground", hint: "/playground", group: "Pages", icon: SquareTerminal, onSelect: go("/playground") },
      { id: "page-search", label: "Vector Search", hint: "/search", group: "Pages", icon: Search, onSelect: go("/search") },
      { id: "page-snapshots", label: "Snapshots", hint: "/snapshots", group: "Pages", icon: Archive, onSelect: go("/snapshots") },
      { id: "page-logs", label: "Logs", hint: "/logs", group: "Pages", icon: ScrollText, onSelect: go("/logs") },
      { id: "page-help", label: "Help & docs", hint: "/help", group: "Pages", icon: HelpCircle, onSelect: go("/help") },
    ];

    const projectItems: PaletteEntry[] = projects.map((p) => ({
      id: `proj-${p.name}`,
      label: p.name,
      hint: p.status === "running" ? "running" : "at rest",
      group: "Projects",
      icon: Layers,
      onSelect: go(`/projects/${encodeURIComponent(p.name)}`),
    }));

    const actions: PaletteEntry[] = [
      {
        id: "act-settings",
        label: "Open settings",
        hint: "⌘,",
        group: "Actions",
        icon: Settings,
        onSelect: () => {
          onOpenChange(false);
          window.dispatchEvent(new CustomEvent("valori:open-settings"));
        },
      },
    ];

    return [...pages, ...projectItems, ...actions];
  }, [isStandalone, projects, router, onOpenChange]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return entries;
    return entries.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        (item.hint?.toLowerCase().includes(q) ?? false) ||
        item.group.toLowerCase().includes(q),
    );
  }, [entries, query]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (filtered.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIndex((i) => (i + 1) % filtered.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIndex((i) => (i - 1 + filtered.length) % filtered.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      filtered[activeIndex]?.onSelect();
    }
  };

  const groups = (["Pages", "Projects", "Actions"] as const).filter((g) =>
    filtered.some((item) => item.group === g),
  );

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        className="max-w-lg gap-0 overflow-hidden border-border bg-popover p-0 shadow-[var(--shadow-e-lg)]"
      >
        <DialogTitle className="sr-only">Command palette</DialogTitle>
        <div className="flex items-center gap-2.5 border-b border-border px-3.5">
          <Search className="size-4 shrink-0 text-muted-foreground" aria-hidden />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Jump to page, project, or action…"
            className="h-11 w-full bg-transparent text-sm text-foreground outline-none placeholder:text-muted-foreground"
          />
          <kbd className="inline-flex h-5 shrink-0 items-center rounded border border-border bg-raised px-1.5 font-mono text-[0.6875rem] text-muted-foreground">
            ESC
          </kbd>
        </div>

        <div className="max-h-80 overflow-y-auto p-2">
          {filtered.length === 0 ? (
            <div className="py-10 text-center text-sm text-muted-foreground">
              No matching pages or projects.
            </div>
          ) : (
            groups.map((group) => (
              <div key={group} className="mb-2 last:mb-0">
                <p className="px-2.5 py-1.5 text-xs font-medium text-subtle">{group}</p>
                <div className="space-y-0.5">
                  {filtered
                    .filter((item) => item.group === group)
                    .map((item) => {
                      const idx = filtered.indexOf(item);
                      const active = idx === activeIndex;
                      const Icon = item.icon;
                      return (
                        <button
                          key={item.id}
                          type="button"
                          onMouseEnter={() => setActiveIndex(idx)}
                          onClick={item.onSelect}
                          className={cn(
                            "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-sm transition-colors",
                            active
                              ? "bg-accent text-foreground"
                              : "text-muted-foreground hover:bg-accent/60 hover:text-foreground",
                          )}
                        >
                          <Icon className="size-4 shrink-0" aria-hidden />
                          <span className="truncate font-medium">{item.label}</span>
                          {item.hint ? (
                            <span className="ml-auto font-mono text-xs text-muted-foreground">{item.hint}</span>
                          ) : null}
                        </button>
                      );
                    })}
                </div>
              </div>
            ))
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
