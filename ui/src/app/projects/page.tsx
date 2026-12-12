"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { Folder, Plus, Search, RefreshCw } from "lucide-react";
import { useProjectManifest } from "@/lib/hooks/useProjectManifest";
import { forgetProject } from "@/lib/native";
import { ProjectCard } from "@/components/projects/ProjectCard";
import { CreateProjectDialog } from "@/components/projects/CreateProjectDialog";
import { DeleteProjectDialog } from "@/components/projects/DeleteProjectDialog";
import { LocalRenameDialog } from "@/components/projects/LocalRenameDialog";
import { ProjectModePicker } from "@/components/projects/ProjectModePicker";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { PageHeader } from "@/components/ui/page-header";
import { EmptyState } from "@/components/ui/empty-state";
import { CardsSkeleton } from "@/components/ui/skeleton";

export default function ProjectsOverviewPage() {
  const router = useRouter();
  const { projects, isLoading, create, open, rename, remove, refresh } = useProjectManifest();
  const [filter, setFilter] = useState("");
  const [pickerOpen, setPickerOpen] = useState(false);
  const [createOpen, setCreateOpen] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<string | null>(null);
  const [renameTarget, setRenameTarget] = useState<string | null>(null);

  const filteredProjects = projects.filter((p) =>
    p.name.toLowerCase().includes(filter.toLowerCase().trim())
  );

  return (
    <div className="container-page flex flex-col gap-6">
      <PageHeader
        title="Projects"
        subtitle="Manage your vector storage projects, collections, and nodes"
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              onClick={() => refresh()}
              className="gap-1.5"
            >
              <RefreshCw size={13} className={isLoading ? "animate-spin" : ""} />
              Refresh
            </Button>
            <Button
              size="sm"
              onClick={() => setPickerOpen(true)}
              className="gap-1.5"
            >
              <Plus size={14} />
              New project
            </Button>
          </>
        }
      />

      {/* Search Filter */}
      <div className="relative max-w-sm">
        <Search size={14} className="absolute left-3 top-1/2 -translate-y-1/2 text-muted-foreground" />
        <Input
          placeholder="Filter projects by name…"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          className="pl-9 h-9 text-sm bg-surface"
        />
      </div>

      {/* Projects Grid */}
      {isLoading && projects.length === 0 ? (
        <CardsSkeleton count={3} className="grid-cols-1 md:grid-cols-2 lg:grid-cols-3 sm:grid-cols-2 xl:grid-cols-3" />
      ) : projects.length === 0 ? (
        <EmptyState
          icon={Folder}
          title="No projects found"
          description="Create your first vector storage project to organize collections and search vectors."
          action={
            <Button size="sm" onClick={() => setPickerOpen(true)} className="gap-1.5">
              <Plus size={14} />
              Create project
            </Button>
          }
        />
      ) : (
        <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-5">
          {filteredProjects.map((p) => (
            <ProjectCard
              key={p.name}
              data={{
                kind: "local",
                name: p.name,
                status: p.status,
                port: p.port,
                nodesRunning: p.nodesRunning,
                nodesTotal: p.nodesTotal,
                shardCount: p.shardCount,
                records: p.records,
                collections: p.collections,
                href: `/projects/${encodeURIComponent(p.name)}`,
              }}
              onRename={() => setRenameTarget(p.name)}
              onDelete={() => setDeleteTarget(p.name)}
            />
          ))}
        </div>
      )}

      {/* Dialogs */}
      <ProjectModePicker
        open={pickerOpen}
        onClose={() => setPickerOpen(false)}
        onLocal={() => setCreateOpen(true)}
      />

      <CreateProjectDialog
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        onCreate={async (name, replication, shardCount) => {
          const entry = await create({ name, replication, shardCount });
          if (!entry) return;
          const ok = await open(name);
          if (ok) router.push(`/projects/${encodeURIComponent(name)}`);
        }}
      />

      {deleteTarget && (
        <DeleteProjectDialog
          name={deleteTarget}
          open={Boolean(deleteTarget)}
          onClose={() => setDeleteTarget(null)}
          onDelete={async () => {
            await remove(deleteTarget);
            forgetProject(deleteTarget).catch(() => {});
            setDeleteTarget(null);
          }}
        />
      )}

      {renameTarget && (
        <LocalRenameDialog
          name={renameTarget}
          onClose={() => setRenameTarget(null)}
          onSuccess={async (newName) => {
            await rename(renameTarget, newName);
            setRenameTarget(null);
          }}
        />
      )}
    </div>
  );
}
