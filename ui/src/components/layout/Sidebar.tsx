"use client";

import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { Logo, ValoriMark } from "@/components/brand/logo";
import { useState, useEffect, useRef } from "react";
import { cn } from "@/lib/utils";
import { useCluster } from "@/lib/hooks/useCluster";
import { useProjectManifest } from "@/lib/hooks/useProjectManifest";
import { useHealth } from "@/lib/hooks/useHealth";
import { CreateProjectDialog } from "@/components/projects/CreateProjectDialog";
import { ProjectModePicker } from "@/components/projects/ProjectModePicker";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { getPreference, nativeAvailable } from "@/lib/native";
import { SettingsPopover, type PopoverPos } from "@/components/layout/SettingsPopover";
import { PROJECT_FEATURE_NAV } from "@valori/studio";
import {
  ShieldCheck,
  Network,
  ChevronRight,
  PanelLeftClose,
  Plus,
  Settings,
  Layers,
  Radio,
  Server,
  Rocket,
  Home,
  ScrollText,
  Search,
  Activity,
  BarChart2,
  SquareTerminal,
  Cloud,
  X,
} from "lucide-react";

type NavItem = {
  href: string;
  label: string;
  Icon: React.ComponentType<{ size?: number; className?: string }>;
};

function featureLabel(key: string, fallback: string): string {
  return PROJECT_FEATURE_NAV.find((f) => f.key === key)?.label ?? fallback;
}

function SidebarTip({
  label,
  shortcut,
  show,
  children,
}: {
  label: string;
  shortcut?: string;
  show: boolean;
  children: React.ReactElement;
}) {
  if (!show) return children;
  return (
    <Tooltip>
      <TooltipTrigger render={children} />
      <TooltipContent side="right" sideOffset={10}>
        {label}
        {shortcut ? <span className="ml-1.5 opacity-60">{shortcut}</span> : null}
      </TooltipContent>
    </Tooltip>
  );
}

function NavLink({
  item,
  active,
  collapsed,
}: {
  item: NavItem;
  active: boolean;
  collapsed: boolean;
}) {
  return (
    <SidebarTip label={item.label} show={collapsed}>
      <Link
        href={item.href}
        aria-current={active ? "page" : undefined}
        aria-label={collapsed ? item.label : undefined}
        className={cn(
          "relative flex h-9 items-center gap-2.5 rounded-lg px-2.5 text-[0.875rem] transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
          collapsed && "justify-center px-0",
          active
            ? "bg-sidebar-accent font-medium text-foreground"
            : "text-muted-foreground hover:bg-sidebar-accent/70 hover:text-foreground",
        )}
      >
        {active ? (
          <span aria-hidden className="absolute top-2 bottom-2 left-0 w-[3px] rounded-full bg-primary" />
        ) : null}
        <item.Icon
          size={16}
          className={cn("shrink-0", active ? "text-primary" : "text-muted-foreground")}
        />
        {collapsed ? <span className="sr-only">{item.label}</span> : <span className="truncate">{item.label}</span>}
      </Link>
    </SidebarTip>
  );
}

function StatusFooter({
  collapsed,
  settingsOpen,
  onSettingsToggle,
}: {
  collapsed: boolean;
  settingsOpen: boolean;
  onSettingsToggle: () => void;
}) {
  const settingsBtnRef = useRef<HTMLButtonElement | null>(null);
  const [popoverPos, setPopoverPos] = useState<PopoverPos | null>(null);
  const { online, status } = useHealth();
  const { isStandalone, isLeader, members, nodeId } = useCluster();

  const dotColor =
    !online               ? "bg-danger animate-pulse" :
    status === "ok"       ? "bg-success" :
    status === "degraded" ? "bg-warning" :
                            "bg-danger animate-pulse";

  const textColor =
    !online               ? "text-danger" :
    status === "ok"       ? "text-success" :
    status === "degraded" ? "text-warning" :
                            "text-danger";

  const mode = isStandalone ? "Standalone" : "Cluster";
  const ModeIcon = isStandalone ? Server : Radio;

  const statusLabel = !online
    ? "unreachable"
    : !isStandalone && members.length > 0
    ? isLeader ? "leader" : "follower"
    : status ?? "connected";

  function handleSettingsToggle() {
    if (!settingsOpen && settingsBtnRef.current) {
      const r = settingsBtnRef.current.getBoundingClientRect();
      setPopoverPos({ left: r.left, bottom: window.innerHeight - r.top + 6 });
    }
    onSettingsToggle();
  }

  return (
    <div className="shrink-0 border-t border-sidebar-border p-3 flex flex-col gap-2">
      <SettingsPopover open={settingsOpen} onClose={handleSettingsToggle} pos={popoverPos} />

      {collapsed ? (
        <div className="flex flex-col items-center gap-2">
          <SidebarTip label={`${mode}: ${statusLabel}`} show>
            <span className={cn("size-2 rounded-full shrink-0", dotColor)} aria-label={statusLabel} />
          </SidebarTip>
          <SidebarTip label="Settings" shortcut="⌘," show>
            <button
              ref={settingsBtnRef}
              onClick={handleSettingsToggle}
              aria-label="Settings"
              className="grid size-9 place-items-center rounded-lg text-muted-foreground hover:bg-sidebar-accent hover:text-foreground transition-colors"
            >
              <Settings className="size-4" aria-hidden />
            </button>
          </SidebarTip>
        </div>
      ) : (
        <>
          <div className="rounded-lg border border-border bg-surface px-3 py-2 flex items-center gap-2.5">
            <ModeIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
            <div className="flex-1 min-w-0">
              <div className="flex items-center gap-1.5 flex-wrap">
                <span className="text-xs font-semibold text-foreground">{mode}</span>
                {!isStandalone && members.length > 0 && (
                  <span className="font-mono text-[0.6875rem] text-muted-foreground tabular-nums">
                    node-{nodeId} · {members.length}
                  </span>
                )}
              </div>
              <div className="flex items-center gap-1.5 mt-0.5">
                <span className={cn("size-1.5 rounded-full shrink-0", dotColor)} />
                <span className={cn("text-xs", textColor)}>{statusLabel}</span>
              </div>
            </div>
          </div>

          <button
            ref={settingsBtnRef}
            onClick={handleSettingsToggle}
            className="flex h-9 items-center gap-2.5 rounded-lg px-2.5 text-[0.875rem] text-muted-foreground hover:bg-sidebar-accent/70 hover:text-foreground transition-colors w-full"
          >
            <Settings className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            <span>Settings</span>
          </button>
        </>
      )}
    </div>
  );
}

export function Sidebar({
  onOpenPalette,
  mobileOpen = false,
  onMobileOpenChange,
}: {
  onOpenPalette?: () => void;
  mobileOpen?: boolean;
  onMobileOpenChange?: (open: boolean) => void;
}) {
  const path = usePathname();
  const router = useRouter();

  const [collapsed, setCollapsed] = useState(() => {
    if (typeof window !== "undefined") {
      return localStorage.getItem("sidebar-collapsed") === "true";
    }
    return false;
  });
  const [settingsOpen, setSettingsOpen] = useState(false);

  const toggleCollapse = () => {
    const next = !collapsed;
    setCollapsed(next);
    localStorage.setItem("sidebar-collapsed", String(next));
    if (next) setSettingsOpen(false);
  };

  // ⌘B / Ctrl+B — collapse/expand
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "b") {
        e.preventDefault();
        toggleCollapse();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [collapsed]);

  // Native app-menu "New Project" (⌘N) fires a custom DOM event.
  useEffect(() => {
    function onNativeNew() {
      setPickerOpen(true);
    }
    window.addEventListener("valori:new-project", onNativeNew);
    return () => window.removeEventListener("valori:new-project", onNativeNew);
  }, []);

  const { projects, isLoading, create, open } = useProjectManifest();
  const { isStandalone } = useCluster();
  const [createOpen, setCreateOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [workspaceDir, setWorkspaceDir] = useState<string | null>(null);

  useEffect(() => {
    if (nativeAvailable()) {
      getPreference<string>("workspaceDir").then(setWorkspaceDir).catch(() => {});
    }
  }, []);

  const [cloudProjects, setCloudProjects] = useState<{ id: string; name: string; status: string }[]>([]);
  useEffect(() => {
    if (!process.env.NEXT_PUBLIC_SUPABASE_URL) return;
    (async () => {
      const { createClient } = await import("@/utils/supabase/client");
      const supabase = createClient();
      const { data: { session } } = await supabase.auth.getSession();
      if (!session) return;
      const { data: memberships } = await supabase
        .from("org_members")
        .select("organizations(id)")
        .eq("user_id", session.user.id)
        .limit(1);
      const org = (memberships?.[0] as { organizations: { id: string } } | undefined)?.organizations;
      if (!org) return;
      const { data: cloudProjectRows } = await supabase
        .from("projects")
        .select("id, name, status")
        .eq("org_id", org.id)
        .neq("status", "deleted")
        .neq("status", "archived")
        .order("created_at", { ascending: false });
      setCloudProjects(cloudProjectRows ?? []);
    })();
  }, []);

  const isActive = (href: string) => path === href || (href !== "/" && path.startsWith(href + "/"));

  const triggerPalette = () => {
    if (onOpenPalette) {
      onOpenPalette();
    } else {
      router.push("/search");
    }
  };

  const renderSidebarBody = (isCollapsed: boolean, isMobile = false) => (
    <div className="flex h-full min-h-0 flex-col">
      {/* Brand + collapse/close toggle */}
      <div className={cn("flex h-14 shrink-0 items-center px-3", isCollapsed ? "justify-center" : "justify-between")}>
        {isCollapsed && !isMobile ? (
          <SidebarTip label="Expand sidebar" shortcut="⌘B" show>
            <button
              type="button"
              onClick={toggleCollapse}
              aria-label="Expand sidebar"
              className="group grid size-9 place-items-center rounded-lg text-foreground transition-colors hover:bg-sidebar-accent"
            >
              <ValoriMark className="size-5" animated />
            </button>
          </SidebarTip>
        ) : (
          <>
            <Link href="/" className="rounded-md p-1">
              <Logo />
            </Link>
            {isMobile ? (
              <button
                type="button"
                onClick={() => onMobileOpenChange?.(false)}
                aria-label="Close navigation"
                className="grid size-8 place-items-center rounded-lg text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground"
              >
                <X className="size-4" aria-hidden />
              </button>
            ) : (
              <SidebarTip label="Collapse sidebar" shortcut="⌘B" show>
                <button
                  type="button"
                  onClick={toggleCollapse}
                  aria-label="Collapse sidebar"
                  aria-expanded={!isCollapsed}
                  className="grid size-8 place-items-center rounded-lg text-muted-foreground transition-colors hover:bg-sidebar-accent hover:text-foreground"
                >
                  <PanelLeftClose className="size-[1.125rem]" aria-hidden />
                </button>
              </SidebarTip>
            )}
          </>
        )}
      </div>

      {/* Search / Command palette trigger */}
      <div className={cn("shrink-0 px-3 pb-3", isCollapsed && "px-2")}>
        <SidebarTip label="Search & jump" shortcut="⌘K" show={isCollapsed}>
          <button
            type="button"
            onClick={() => {
              if (isMobile) onMobileOpenChange?.(false);
              triggerPalette();
            }}
            aria-label="Search and jump to"
            className={cn(
              "flex h-9 w-full items-center gap-2 rounded-lg border border-border bg-background text-[0.8125rem] text-muted-foreground transition-colors hover:border-hairline-strong hover:text-foreground",
              isCollapsed ? "justify-center px-0" : "px-2.5",
            )}
          >
            <Search className="size-4 shrink-0" aria-hidden />
            {!isCollapsed ? (
              <>
                <span>Search</span>
                <kbd className="ml-auto inline-flex h-5 items-center rounded border border-border bg-raised px-1.5 font-mono text-[0.6875rem] leading-none">
                  ⌘K
                </kbd>
              </>
            ) : null}
          </button>
        </SidebarTip>
      </div>

      {/* Scrollable nav */}
      <nav aria-label="Primary" className="no-scrollbar min-h-0 flex-1 overflow-y-auto px-3 pb-4">
        <div className="space-y-0.5">
          <NavLink item={{ href: "/", label: "Workspace", Icon: Home }} active={path === "/"} collapsed={isCollapsed} />
          {!isStandalone && (
            <NavLink
              item={{ href: "/cluster", label: featureLabel("cluster", "Cluster"), Icon: Network }}
              active={isActive("/cluster")}
              collapsed={isCollapsed}
            />
          )}
          <NavLink
            item={{ href: "/operations", label: featureLabel("operations", "Operations"), Icon: Activity }}
            active={isActive("/operations")}
            collapsed={isCollapsed}
          />
          <NavLink
            item={{ href: "/metrics", label: featureLabel("metrics", "Metrics"), Icon: BarChart2 }}
            active={isActive("/metrics")}
            collapsed={isCollapsed}
          />
          <NavLink
            item={{ href: "/proof", label: featureLabel("proof", "Proof"), Icon: ShieldCheck }}
            active={isActive("/proof")}
            collapsed={isCollapsed}
          />
          <NavLink item={{ href: "/audit", label: "Audit Trail", Icon: ScrollText }} active={isActive("/audit")} collapsed={isCollapsed} />
          <NavLink item={{ href: "/launch", label: "Launch", Icon: Rocket }} active={isActive("/launch")} collapsed={isCollapsed} />
          <NavLink
            item={{ href: "/playground", label: featureLabel("playground", "Playground"), Icon: SquareTerminal }}
            active={isActive("/playground")}
            collapsed={isCollapsed}
          />
        </div>

        {/* Projects */}
        <div className="mt-5">
          {isCollapsed ? (
            <div className="mb-2 flex flex-col items-center gap-2">
              <div aria-hidden className="h-px w-6 bg-sidebar-border" />
              <SidebarTip label="New project" show>
                <button
                  onClick={() => setPickerOpen(true)}
                  aria-label="New project"
                  className="grid size-9 place-items-center rounded-lg text-muted-foreground hover:bg-sidebar-accent hover:text-foreground transition-colors"
                >
                  <Plus className="size-4" aria-hidden />
                </button>
              </SidebarTip>
            </div>
          ) : (
            <div className="mb-1.5 flex items-center justify-between px-2.5">
              <Link
                href="/projects"
                className="text-xs font-medium text-subtle hover:text-foreground transition-colors select-none"
              >
                Projects
              </Link>
              <button
                onClick={() => setPickerOpen(true)}
                title="New project"
                className="inline-flex items-center gap-0.5 rounded-md px-1.5 py-0.5 text-xs font-medium text-muted-foreground hover:bg-sidebar-accent hover:text-foreground transition-colors"
              >
                <Plus className="size-3" aria-hidden />
                New
              </button>
            </div>
          )}

          <div className="space-y-0.5">
            {isLoading ? (
              <div className="flex flex-col gap-1.5 px-1 pt-1">
                {[1, 2, 3].map((i) => (
                  <Skeleton key={i} className={cn(isCollapsed ? "size-9 mx-auto" : "h-8")} />
                ))}
              </div>
            ) : projects.length === 0 ? (
              !isCollapsed && (
                <button
                  onClick={() => setPickerOpen(true)}
                  className="mt-1 flex w-full items-center justify-center gap-1.5 rounded-lg border border-dashed border-hairline-strong py-3 text-xs text-muted-foreground hover:text-foreground transition-colors"
                >
                  <Plus className="size-3.5" aria-hidden />
                  Create first project
                </button>
              )
            ) : (
              projects.map((p) => {
                const href = `/projects/${encodeURIComponent(p.name)}`;
                const active = path === href || path.startsWith(href + "/");
                const running = p.status === "running" || p.status === "starting";
                const cols = Array.from(new Set(p.collections || []));

                if (isCollapsed) {
                  return (
                    <SidebarTip key={p.name} label={p.name} show>
                      <Link
                        href={href}
                        aria-label={p.name}
                        aria-current={active ? "page" : undefined}
                        className={cn(
                          "relative mx-auto flex size-9 items-center justify-center rounded-lg transition-colors",
                          active
                            ? "bg-sidebar-accent text-foreground"
                            : "text-muted-foreground hover:bg-sidebar-accent/70 hover:text-foreground",
                        )}
                      >
                        {active ? (
                          <span aria-hidden className="absolute top-2 bottom-2 left-0 w-[3px] rounded-full bg-primary" />
                        ) : null}
                        <Layers className={cn("size-4", active && "text-primary")} aria-hidden />
                        <span
                          className={cn(
                            "absolute top-1.5 right-1.5 size-1.5 rounded-full",
                            running ? "bg-success" : "bg-subtle/40",
                          )}
                        />
                      </Link>
                    </SidebarTip>
                  );
                }

                return (
                  <div key={p.name}>
                    <Link
                      href={href}
                      aria-current={active ? "page" : undefined}
                      className={cn(
                        "relative flex h-8 items-center justify-between rounded-lg px-2.5 text-[0.8125rem] transition-colors",
                        active
                          ? "bg-sidebar-accent font-medium text-foreground"
                          : "text-muted-foreground hover:bg-sidebar-accent/70 hover:text-foreground",
                      )}
                    >
                      {active ? (
                        <span aria-hidden className="absolute top-1.5 bottom-1.5 left-0 w-[3px] rounded-full bg-primary" />
                      ) : null}
                      <span className="flex items-center gap-2 truncate">
                        <Layers className={cn("size-3.5 shrink-0", active && "text-primary")} aria-hidden />
                        <span className="truncate">{p.name}</span>
                      </span>
                      <span
                        className={cn("ml-1 size-2 rounded-full shrink-0", running ? "bg-success" : "bg-subtle/40")}
                        title={p.nodesTotal > 1 ? `${p.nodesRunning}/${p.nodesTotal} nodes running` : running ? "running" : "at rest"}
                      />
                    </Link>

                    {active && cols.length > 0 && (
                      <div className="ml-4 mt-0.5 flex flex-col gap-0.5 border-l border-sidebar-border pl-2">
                        {cols.map((col) => {
                          const colHref = `${href}/${encodeURIComponent(col)}`;
                          return (
                            <Link
                              key={col}
                              href={colHref}
                              className={cn(
                                "flex items-center gap-1.5 rounded-md px-2 py-1.5 text-xs transition-colors truncate",
                                path === colHref
                                  ? "bg-sidebar-accent font-medium text-foreground"
                                  : "text-muted-foreground hover:bg-sidebar-accent/70 hover:text-foreground",
                              )}
                            >
                              <ChevronRight className="size-3 shrink-0 opacity-50" aria-hidden />
                              <span className="truncate">{col}</span>
                            </Link>
                          );
                        })}
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </div>
        </div>

        {/* Cloud projects */}
        {!isCollapsed && cloudProjects.length > 0 && (
          <div className="mt-5">
            <p className="mb-1.5 px-2.5 text-xs font-medium text-subtle select-none">Cloud Projects</p>
            <div className="space-y-0.5">
              {cloudProjects.map((p) => {
                const href = `/cloud/projects/${p.id}`;
                const active = path === href || path.startsWith(href + "/");
                return (
                  <Link
                    key={p.id}
                    href={href}
                    className={cn(
                      "relative flex h-8 items-center justify-between rounded-lg px-2.5 text-[0.8125rem] transition-colors",
                      active
                        ? "bg-sidebar-accent font-medium text-foreground"
                        : "text-muted-foreground hover:bg-sidebar-accent/70 hover:text-foreground",
                    )}
                  >
                    {active ? (
                      <span aria-hidden className="absolute top-1.5 bottom-1.5 left-0 w-[3px] rounded-full bg-primary" />
                    ) : null}
                    <span className="flex items-center gap-2 truncate">
                      <Cloud className={cn("size-3.5 shrink-0", active && "text-primary")} aria-hidden />
                      <span className="truncate">{p.name}</span>
                    </span>
                    <span
                      className={cn("ml-1 size-2 rounded-full shrink-0", p.status === "active" ? "bg-success" : "bg-subtle/40")}
                      title={p.status}
                    />
                  </Link>
                );
              })}
            </div>
          </div>
        )}
      </nav>

      <StatusFooter
        collapsed={isCollapsed}
        settingsOpen={settingsOpen}
        onSettingsToggle={() => setSettingsOpen((o) => !o)}
      />
    </div>
  );

  return (
    <>
      {/* Desktop sticky sidebar */}
      <aside
        aria-label="Valori application navigation sidebar"
        data-collapsed={collapsed || undefined}
        className={cn(
          "hidden h-screen shrink-0 flex-col border-r border-sidebar-border bg-sidebar transition-[width] duration-200 ease-out motion-reduce:transition-none lg:flex",
          collapsed ? "w-16" : "w-64",
        )}
      >
        {renderSidebarBody(collapsed, false)}
      </aside>

      {/* Mobile slide-over drawer */}
      {mobileOpen ? (
        <div className="fixed inset-0 z-50 lg:hidden" role="dialog" aria-modal="true" aria-label="Navigation">
          <div
            className="fixed inset-0 bg-black/50 backdrop-blur-xs"
            onClick={() => onMobileOpenChange?.(false)}
          />
          <aside className="fixed inset-y-0 left-0 z-10 flex w-72 flex-col border-r border-sidebar-border bg-sidebar shadow-[var(--shadow-e-lg)]">
            {renderSidebarBody(false, true)}
          </aside>
        </div>
      ) : null}

      <ProjectModePicker
        open={pickerOpen}
        onClose={() => setPickerOpen(false)}
        onLocal={() => setCreateOpen(true)}
      />

      <CreateProjectDialog
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        workspaceDir={workspaceDir}
        onCreate={async (name, replication, shardCount) => {
          const entry = await create({ name, replication, shardCount });
          if (!entry) return;
          await open(name);
          router.push(`/projects/${encodeURIComponent(name)}`);
        }}
      />
    </>
  );
}
