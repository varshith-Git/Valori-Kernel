"use client";

import { useState, useCallback } from "react";
import useSWR, { mutate as globalMutate } from "swr";
import { SnapshotsView } from "@valori/studio";
import { useProjectManifest } from "@/lib/hooks/useProjectManifest";
import { LocalFilesPanel } from "@/components/snapshots/LocalFilesPanel";
import { LOCAL_CONNECTION_PROJECT_ID } from "@/lib/local-runtime/transport";
import { resolveLocalCapabilities } from "@/lib/local-runtime/capabilities";
import { PageHeader } from "@/components/ui/page-header";
import { toast } from "@/lib/toast";

export default function SnapshotsPage() {
  const showToast = useCallback((msg: string, ok = true) => {
    toast(msg, ok ? "success" : "error");
  }, []);

  const [selecting, setSelecting] = useState<string | null>(null);
  const { projects, open: openProject } = useProjectManifest();

  const { data: conn } = useSWR<{ url: string }>("/api/connection", (url: string) => fetch(url).then((r) => r.json()), { revalidateOnFocus: false });
  const activePort = (() => {
    if (!conn?.url) return null;
    try { return parseInt(new URL(conn.url).port || "3000", 10); }
    catch { return null; }
  })();

  async function handleSelectProject(name: string) {
    setSelecting(name);
    try {
      await openProject(name);
      await globalMutate(() => true);
    } finally {
      setSelecting(null);
    }
  }

  return (
    <div className="container-page flex flex-col gap-6">
      <PageHeader
        title="Snapshots"
        subtitle="Point-in-time captures of the kernel state — save, download, or restore instantly."
        actions={
          projects.length > 0 ? (
            <div className="flex items-center gap-2 shrink-0 flex-wrap">
              <span className="text-xs text-muted-foreground">Project</span>
              <div className="flex gap-1.5 flex-wrap justify-end">
                {projects.map((p) => {
                  const isActive = p.port === activePort;
                  const isSel = selecting === p.name;
                  return (
                    <button
                      key={p.name}
                      onClick={() => !isActive && handleSelectProject(p.name)}
                      disabled={isSel}
                      title={`Port :${p.port} · ${p.status}`}
                      className={`flex items-center gap-1.5 px-2.5 py-1 rounded-lg border text-xs transition-colors ${
                        isActive
                          ? "border-primary bg-accent font-medium text-foreground cursor-default"
                          : "border-border bg-surface text-muted-foreground hover:text-foreground hover:border-border-strong"
                      } disabled:opacity-60`}
                    >
                      <span className={`size-1.5 rounded-full shrink-0 ${
                        p.status === "running" ? "bg-success" :
                        p.status === "error"   ? "bg-danger" : "bg-subtle"
                      }`} />
                      {p.name}
                      {isSel && <span className="opacity-60">…</span>}
                    </button>
                  );
                })}
              </div>
            </div>
          ) : undefined
        }
      />

      <SnapshotsView
        projectId={LOCAL_CONNECTION_PROJECT_ID}
        capabilities={resolveLocalCapabilities()}
        localFilesPanel={<LocalFilesPanel onToast={showToast} />}
      />
    </div>
  );
}
