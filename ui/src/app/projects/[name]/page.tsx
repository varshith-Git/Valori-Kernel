"use client";

import { use, useState, useEffect } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { CollectionList } from "@/components/collections/CollectionList";
import { useCollections } from "@/lib/hooks/useCollections";
import { useHealth } from "@/lib/hooks/useHealth";
import { useProof } from "@/lib/hooks/useProof";
import { CopyBtn } from "@/components/ui/copy-btn";
import { StatusBadge } from "@/components/ui/status-badge";
import { Button } from "@/components/ui/button";
import { MetricCard } from "@/components/ui/metric-card";
import { PageHeader } from "@/components/ui/page-header";
import { Panel } from "@/components/ui/panel";
import { Section } from "@/components/ui/section";
import { DeleteProjectDialog } from "@/components/projects/DeleteProjectDialog";
import { useProjectManifest } from "@/lib/hooks/useProjectManifest";
import { forgetProject } from "@/lib/native";

export default function ProjectPage({
  params,
}: {
  params: Promise<{ name: string }>;
}) {
  const { name } = use(params);
  const project = decodeURIComponent(name);
  const { online } = useHealth();

  return (
    <div className="container-page flex flex-col gap-6">
      <PageHeader
        title={project}
        back={{ href: "/projects", label: "Projects" }}
        actions={
          <StatusBadge tone={online ? "success" : "neutral"}>
            {online ? "Online" : "Offline"}
          </StatusBadge>
        }
      />

      {/* Tabs */}
      <Tabs defaultValue="collections">
        <TabsList className="inline-flex bg-muted rounded-lg p-1 h-auto gap-0.5 w-auto justify-start">
          {[
            { value: "collections", label: "Collections" },
            { value: "metrics",     label: "Metrics" },
            { value: "settings",    label: "Settings" },
          ].map(({ value, label }) => (
            <TabsTrigger
              key={value}
              value={value}
              className="rounded-md border-0 text-muted-foreground bg-transparent px-4 py-1.5 text-sm font-medium transition-all data-[state=active]:bg-popover data-[state=active]:text-foreground data-[state=active]:shadow-e-sm hover:text-foreground"
            >
              {label}
            </TabsTrigger>
          ))}
        </TabsList>

        <TabsContent value="collections" className="mt-5">
          <CollectionsTab project={project} />
        </TabsContent>
        <TabsContent value="metrics" className="mt-5">
          <MetricsTab project={project} />
        </TabsContent>
        <TabsContent value="settings" className="mt-5">
          <SettingsTab project={project} />
        </TabsContent>
      </Tabs>
    </div>
  );
}

function CollectionsTab({ project }: { project: string }) {
  const { collections, collectionDetails, isLoading, create, drop } = useCollections(project);
  return (
    <CollectionList
      project={project}
      collections={collections}
      collectionDetails={collectionDetails}
      isLoading={isLoading}
      onCreate={create}
      onDrop={drop}
    />
  );
}

function MetricsTab({ project }: { project: string }) {
  const { collections } = useCollections(project);
  const { recordCount, chainHeight, dim, fillPct, online } = useHealth();
  const { hash } = useProof();

  const storageBytes =
    recordCount != null && dim != null ? recordCount * dim * 4 : null;
  const storageMB =
    storageBytes != null ? (storageBytes / 1024 / 1024).toFixed(2) : null;

  return (
    <div className="flex flex-col gap-8">
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
        <MetricCard label="Collections" value={String(collections.length)} hint="in this project" />
        <MetricCard
          label="Est. Records"
          value={recordCount != null ? recordCount.toLocaleString() : "—"}
          hint="node total (approx.)"
        />
        <MetricCard
          label="Storage"
          value={storageMB != null ? `${storageMB} MB` : "—"}
          hint={dim != null ? `dim=${dim} × 4 B` : undefined}
        />
        <MetricCard
          label="Fill"
          value={fillPct != null ? `${(fillPct * 100).toFixed(1)}%` : "—"}
          hint="pool utilisation"
          className={fillPct != null && fillPct > 0.85 ? "border-warning/40" : undefined}
        />
      </div>

      <Section title="Request activity">
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <MetricCard
            label="Write requests"
            value={chainHeight != null ? chainHeight.toLocaleString() : "—"}
            hint="events in audit chain"
          />
          <MetricCard label="Read requests" value="—" hint="not tracked by backend" />
          <MetricCard label="Errors" value="—" hint="not tracked by backend" />
        </div>
      </Section>

      <Section title="Node health">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <Panel className="p-4">
            <p className="text-xs font-medium text-muted-foreground">Status</p>
            <div className="mt-2">
              <StatusBadge tone={online ? "success" : "error"} pulse={!online}>
                {online ? "Online" : "Unreachable"}
              </StatusBadge>
            </div>
          </Panel>
          <Panel className="p-4">
            <p className="text-xs font-medium text-muted-foreground">State Hash</p>
            <code className="mt-2 block text-xs font-mono text-foreground truncate" title={hash ?? undefined}>
              {hash ? `${hash.slice(0, 32)}…` : "—"}
            </code>
          </Panel>
        </div>
      </Section>
    </div>
  );
}

function SettingsTab({ project }: { project: string }) {
  const { dim, online } = useHealth();
  const [serverConfig, setServerConfig] = useState<{ api_url: string; auth_configured: boolean } | null>(null);
  const [embedCfg, setEmbedCfg] = useState<{ provider: string; model: string } | null>(null);

  useEffect(() => {
    fetch("/api/config").then(r => r.ok ? r.json() : null).then(d => {
      if (d) setServerConfig(d);
    }).catch(() => {});
    try {
      const raw = localStorage.getItem("valori:embedding_config");
      if (raw) {
        const c = JSON.parse(raw);
        setEmbedCfg({ provider: c.provider ?? "—", model: c.model ?? "—" });
      }
    } catch {}
  }, []);

  return (
    <div className="flex flex-col gap-8 max-w-xl">
      <SettingsGroup title="Connection">
        <SettingRow label="Backend URL" value={serverConfig?.api_url ?? "…"} mono copyable />
        <SettingRow
          label="Status"
          value={online ? "Connected" : "Unreachable"}
          highlight={online ? "green" : "red"}
        />
        <div className="px-4 py-3 flex items-center justify-between">
          <div>
            <p className="text-sm text-foreground">Authentication</p>
            <p className="text-xs text-muted-foreground">
              {serverConfig
                ? serverConfig.auth_configured
                  ? "VALORI_AUTH_TOKEN is set on the server"
                  : "No auth token — open access"
                : "…"}
            </p>
          </div>
          <StatusBadge tone={serverConfig?.auth_configured ? "success" : "neutral"}>
            {serverConfig?.auth_configured ? "secured" : "open"}
          </StatusBadge>
        </div>
      </SettingsGroup>

      <SettingsGroup title="Index configuration">
        <SettingRow label="Dimension" value={dim != null ? String(dim) : "—"} />
        <SettingRow label="Namespace prefix" value={`${project}--*`} mono />
        <SettingRow label="Max namespaces" value="1 024" sub="MAX_NAMESPACES hard limit" />
      </SettingsGroup>

      <SettingsGroup title="Embedding (text search)">
        <div className="px-4 py-4 flex flex-col gap-3">
          <div className="flex items-center justify-between gap-3">
            <div>
              <p className="text-sm text-foreground">Active embedding model</p>
              <p className="text-xs text-muted-foreground">
                Shared across all projects — configure in{" "}
                <Link href="/settings" className="text-signal-ink hover:underline">
                  Settings
                </Link>
              </p>
            </div>
            {embedCfg && (
              <span className="text-xs font-mono px-2 py-0.5 rounded border border-border bg-raised text-muted-foreground">
                {embedCfg.provider}/{embedCfg.model}
              </span>
            )}
          </div>
          {!embedCfg && (
            <p className="text-xs text-warning">
              No embedding model configured.{" "}
              <Link href="/settings" className="text-signal-ink hover:underline">
                Configure in Settings →
              </Link>
            </p>
          )}
        </div>
      </SettingsGroup>

      <DangerZone project={project} />
    </div>
  );
}

function DangerZone({ project }: { project: string }) {
  const [deleteOpen, setDeleteOpen] = useState(false);
  const { remove } = useProjectManifest();
  const router = useRouter();

  return (
    <>
      <SettingsGroup title="Danger zone">
        <div className="px-4 py-4 flex items-center justify-between gap-3">
          <div>
            <p className="text-sm font-medium text-danger">Delete project</p>
            <p className="text-xs text-muted-foreground">
              Permanently removes this project, its data, and all its collections.
            </p>
          </div>
          <Button
            variant="destructive"
            size="sm"
            onClick={() => setDeleteOpen(true)}
            className="shrink-0 text-xs"
          >
            Delete project
          </Button>
        </div>
      </SettingsGroup>

      {deleteOpen && (
        <DeleteProjectDialog
          name={project}
          open={deleteOpen}
          onClose={() => setDeleteOpen(false)}
          onDelete={async () => {
            await remove(project);
            forgetProject(project).catch(() => {});
            setDeleteOpen(false);
            router.push("/projects");
          }}
        />
      )}
    </>
  );
}

function SettingsGroup({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <Section title={title}>
      <Panel className="divide-y divide-border overflow-hidden">
        {children}
      </Panel>
    </Section>
  );
}

function SettingRow({
  label,
  value,
  sub,
  mono,
  copyable,
  highlight,
}: {
  label: string;
  value: string;
  sub?: string;
  mono?: boolean;
  copyable?: boolean;
  highlight?: "green" | "red";
}) {


  return (
    <div className="flex items-center justify-between px-4 py-3">
      <div>
        <p className="text-sm text-foreground">{label}</p>
        {sub && <p className="text-xs text-muted-foreground">{sub}</p>}
      </div>
      <div className="flex items-center gap-2">
        <span
          className={`text-sm truncate max-w-[200px] ${mono ? "font-mono" : ""} ${
            highlight === "green"
              ? "text-success"
              : highlight === "red"
              ? "text-danger"
              : "text-muted-foreground"
          }`}
        >
          {value}
        </span>
        {copyable && (
          <CopyBtn text={value} label="copy" />
        )}
      </div>
    </div>
  );
}
