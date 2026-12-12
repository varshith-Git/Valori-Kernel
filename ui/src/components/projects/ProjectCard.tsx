"use client";

/**
 * Shared ProjectCard — renders identically for both local daemon projects
 * and cloud-hosted projects. The caller decides which variant to use by
 * passing the appropriate `kind` in the data prop.
 *
 * LOCAL:  Provider = "Local", shows port, records, collections, shards.
 * CLOUD:  Provider = cloud name + region badge, shows node URL, replication.
 */

import Link from "next/link";
import { Box, Monitor, Globe, Server, ExternalLink, MoreVertical, Pencil, Copy, Archive, Trash2 } from "lucide-react";
import { cn } from "@/lib/utils";
import { StatusBadge, type StatusBadgeProps } from "@/components/ui/status-badge";
import { useState, useRef, useEffect } from "react";

// ── Types ─────────────────────────────────────────────────────────────────────

export interface LocalProjectCardData {
  kind: "local";
  name: string;
  status: "stopped" | "starting" | "running" | "error";
  port: number;
  nodesRunning: number;
  nodesTotal: number;
  shardCount: number;
  records?: number;
  collections?: string[];
  href: string;
}

export interface CloudProjectCardData {
  kind: "cloud";
  id: string;
  name: string;
  status: string;
  region: string;
  replication: number;
  nodeUrl: string | null;
  href: string;
}

export type ProjectCardData = LocalProjectCardData | CloudProjectCardData;

// ── Status badge ──────────────────────────────────────────────────────────────

const LOCAL_STATUS: Record<string, { tone: StatusBadgeProps["tone"]; label: string; pulse?: boolean }> = {
  running:  { tone: "success", label: "Running" },
  starting: { tone: "warning", label: "Starting", pulse: true },
  stopped:  { tone: "neutral", label: "Stopped" },
  error:    { tone: "error",   label: "Error" },
};

const CLOUD_STATUS: Record<string, { tone: StatusBadgeProps["tone"]; label: string; pulse?: boolean }> = {
  active:    { tone: "success", label: "Healthy" },
  creating:  { tone: "warning", label: "Creating", pulse: true },
  error:     { tone: "error",   label: "Error" },
  stopped:   { tone: "neutral", label: "Stopped" },
  suspended: { tone: "warning", label: "Suspended" },
};

function StatusPill({ status, map }: {
  status: string;
  map: typeof LOCAL_STATUS;
}) {
  const s = map[status] ?? map.stopped;
  return (
    <StatusBadge tone={s.tone} pulse={s.pulse}>
      {s.label}
    </StatusBadge>
  );
}

// ── Provider helpers ──────────────────────────────────────────────────────────

function regionToProvider(region: string): string {
  if (/^(us|eu|ap|ca|sa|me|af)-/.test(region)) return "AWS";
  if (region.includes("azure")) return "Azure";
  if (region.includes("gcp") || /^(us-central|europe-west|asia-)/.test(region)) return "GCP";
  return "Cloud";
}

function AwsLogo() {
  return (
    <div className="flex flex-col items-center gap-0">
      <span className="font-black text-[16px] tracking-tight text-foreground leading-none">aws</span>
      <svg width="34" height="9" viewBox="0 0 34 9" fill="none">
        <path d="M5 5.5 Q17 10 29 5.5" stroke="#FF9900" strokeWidth="2.2" strokeLinecap="round" fill="none"/>
        <polygon points="27,2.5 31,5.5 27,8.5" fill="#FF9900"/>
      </svg>
    </div>
  );
}

function ProviderCell({ provider, region }: { provider: string; region: string }) {
  return (
    <div className="flex flex-col items-center justify-center gap-1 py-4 px-2">
      <span className="text-[11px] text-muted-foreground">Provider</span>
      {provider === "AWS" ? (
        <AwsLogo />
      ) : provider === "Azure" ? (
        <span className="text-sm font-bold text-blue-600">Azure</span>
      ) : provider === "GCP" ? (
        <span className="text-sm font-bold text-red-500">GCP</span>
      ) : (
        <Globe size={20} className="text-[var(--v-accent)]" />
      )}
      <span className="text-[10px] font-semibold text-muted-foreground font-mono mt-0.5">{region}</span>
    </div>
  );
}

// ── Three-dot menu ────────────────────────────────────────────────────────────

function CardMenu({ onRename, onDuplicate, onArchive, onDelete }: {
  onRename?: () => void;
  onDuplicate?: () => void;
  onArchive?: () => void;
  onDelete?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    function h(e: MouseEvent) {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    }
    document.addEventListener("mousedown", h);
    return () => document.removeEventListener("mousedown", h);
  }, []);

  return (
    <div ref={ref} className="relative" onClick={e => e.preventDefault()}>
      <button
        onClick={e => { e.preventDefault(); e.stopPropagation(); setOpen(v => !v); }}
        className="flex items-center justify-center w-7 h-7 rounded-md text-muted-foreground hover:text-foreground hover:bg-accent transition-colors"
        aria-label="Project options"
      >
        <MoreVertical size={14} />
      </button>
      {open && (
        <div className="absolute right-0 top-full mt-1 z-50 w-40 rounded-xl border border-border bg-popover shadow-e-md py-1 overflow-hidden">
          {onRename && (
            <button
              onClick={e => { e.stopPropagation(); setOpen(false); onRename(); }}
              className="w-full flex items-center gap-2 px-3 py-2 text-sm text-muted-foreground hover:text-foreground hover:bg-accent transition-colors text-left"
            >
              <Pencil size={13} /> Rename
            </button>
          )}
          {onDuplicate && (
            <button
              onClick={e => { e.stopPropagation(); setOpen(false); onDuplicate(); }}
              className="w-full flex items-center gap-2 px-3 py-2 text-sm text-muted-foreground hover:text-foreground hover:bg-accent transition-colors text-left"
            >
              <Copy size={13} /> Duplicate
            </button>
          )}
          {onArchive && (
            <button
              onClick={e => { e.stopPropagation(); setOpen(false); onArchive(); }}
              className="w-full flex items-center gap-2 px-3 py-2 text-sm text-amber-600 dark:text-amber-400 hover:bg-amber-500/10 transition-colors text-left"
            >
              <Archive size={13} /> Archive
            </button>
          )}
          {onDelete && (
            <>
              {(onRename || onDuplicate || onArchive) && <div className="mx-2 my-0.5 border-t border-border/60" />}
              <button
                onClick={e => { e.stopPropagation(); setOpen(false); onDelete(); }}
                className="w-full flex items-center gap-2 px-3 py-2 text-sm text-red-600 dark:text-red-400 hover:bg-red-500/10 transition-colors text-left"
              >
                <Trash2 size={13} /> Delete
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
}

// ── Stat cell ─────────────────────────────────────────────────────────────────

function StatCell({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1 px-4 py-3">
      <span className="text-xs text-muted-foreground">{label}</span>
      <span className="font-mono text-base font-semibold text-foreground leading-none tabular-nums">{value}</span>
    </div>
  );
}

// ── Main component ────────────────────────────────────────────────────────────

export function ProjectCard({
  data,
  onRename,
  onDuplicate,
  onArchive,
  onDelete,
}: {
  data: ProjectCardData;
  onRename?: () => void;
  onDuplicate?: () => void;
  onArchive?: () => void;
  onDelete?: () => void;
}) {
  const isLocal = data.kind === "local";
  const local   = isLocal ? (data as LocalProjectCardData) : null;
  const cloud   = !isLocal ? (data as CloudProjectCardData) : null;
  const provider = cloud ? regionToProvider(cloud.region) : null;

  return (
    <div className="rounded-xl border border-border bg-surface shadow-[0_1px_2px_hsl(var(--shadow-color)/0.04)] hover:border-border-strong transition-colors overflow-hidden flex flex-col">

      {/* Row 1: Icon + Name + Status pill + menu */}
      <div className="flex items-center gap-3 px-4 pt-4 pb-3">
        <div className="size-9 rounded-lg bg-raised border border-border flex items-center justify-center shrink-0 text-foreground">
          <Box size={16} />
        </div>
        <Link
          href={data.href}
          className="flex-1 min-w-0 text-sm font-semibold text-foreground hover:text-signal-ink transition-colors truncate"
          onClick={e => e.stopPropagation()}
        >
          {data.name}
        </Link>
        {isLocal
          ? <StatusPill status={local!.status} map={LOCAL_STATUS} />
          : <StatusPill status={cloud!.status} map={CLOUD_STATUS} />
        }
        {(onRename || onDuplicate || onArchive || onDelete) && (
          <CardMenu
            onRename={onRename}
            onDuplicate={onDuplicate}
            onArchive={onArchive}
            onDelete={onDelete}
          />
        )}
      </div>

      {/* Divider */}
      <div className="border-t border-border" />

      {/* Row 2: 3-column provider / nodes / port|replication */}
      <div className="grid grid-cols-3 divide-x divide-border">

        {/* Provider */}
        {isLocal ? (
          <div className="flex flex-col items-center justify-center gap-1 py-4 px-2">
            <span className="text-xs text-muted-foreground">Provider</span>
            <div className="flex items-center justify-center size-8 rounded-lg bg-raised border border-border text-foreground">
              <Monitor size={15} />
            </div>
            <span className="text-xs font-medium text-foreground">Local</span>
          </div>
        ) : (
          <ProviderCell provider={provider!} region={cloud!.region} />
        )}

        {/* Nodes */}
        <div className="flex flex-col items-center justify-center gap-1 py-4 px-2">
          <span className="text-xs text-muted-foreground">Nodes</span>
          <div className="flex items-center gap-1.5">
            <div className="flex items-center justify-center size-7 rounded-md bg-raised border border-border text-muted-foreground">
              <Server size={13} />
            </div>
            <span className="font-mono text-lg font-semibold text-foreground tabular-nums">
              {isLocal ? local!.nodesRunning : cloud!.replication}
            </span>
          </div>
        </div>

        {/* Port / Replication */}
        <div className="flex flex-col items-center justify-center gap-1 py-4 px-2">
          {isLocal ? (
            <>
              <span className="text-xs text-muted-foreground">Port</span>
              <span className="font-mono text-lg font-semibold text-foreground tabular-nums">{local!.port}</span>
            </>
          ) : (
            <>
              <span className="text-xs text-muted-foreground">Replication</span>
              <span className="font-mono text-lg font-semibold text-foreground tabular-nums">{cloud!.replication}×</span>
            </>
          )}
        </div>
      </div>

      {/* Divider */}
      <div className="border-t border-border" />

      {/* Row 3 */}
      {isLocal ? (
        <div className="grid grid-cols-3 divide-x divide-border">
          <StatCell label="Records"     value={(local!.records ?? 0).toLocaleString()} />
          <StatCell label="Collections" value={local!.collections?.length ?? 1} />
          <StatCell label="Shards"      value={local!.shardCount} />
        </div>
      ) : (
        <div className="px-4 py-3 flex items-center justify-between gap-2">
          <div className="min-w-0">
            <p className="text-xs text-muted-foreground mb-0.5">Node URL</p>
            <p className="text-xs font-mono text-foreground truncate">{cloud!.nodeUrl ?? "—"}</p>
          </div>
          <Link
            href={data.href}
            className="shrink-0 inline-flex items-center gap-1 text-xs font-medium text-signal-ink hover:underline rounded-lg border border-border bg-raised px-2.5 py-1.5"
          >
            Open <ExternalLink size={11} />
          </Link>
        </div>
      )}
    </div>
  );
}
