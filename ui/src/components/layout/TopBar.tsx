"use client";

import { useEffect, useState } from "react";
import { usePathname, useRouter } from "next/navigation";
import { ChevronLeft, Download, Menu, Search, X } from "lucide-react";
import { Breadcrumb } from "./Breadcrumb";
import { installUpdate, nativeAvailable } from "@/lib/native";

interface UpdateInfo {
  version: string;
  body: string;
}

function UpdateBanner({ info, onDismiss }: { info: UpdateInfo; onDismiss: () => void }) {
  const [installing, setInstalling] = useState(false);

  const handleInstall = async () => {
    setInstalling(true);
    try {
      await installUpdate();
      // app restarts — this line won't be reached
    } catch (e) {
      console.error("update failed:", e);
      setInstalling(false);
    }
  };

  return (
    <div className="shrink-0 flex items-center gap-2.5 px-4 py-1.5 bg-signal-soft border-b border-signal/25 text-xs">
      <Download size={12} className="text-signal shrink-0" />
      <span className="text-foreground font-medium">
        Valori {info.version} is available
      </span>
      {info.body && (
        <span className="text-muted-foreground hidden sm:inline truncate max-w-[260px]">
          — {info.body}
        </span>
      )}
      <div className="ml-auto flex items-center gap-2 shrink-0">
        <button
          onClick={handleInstall}
          disabled={installing}
          className="px-2.5 py-0.5 rounded bg-primary text-primary-foreground font-semibold hover:bg-primary-hover disabled:opacity-60 transition-colors"
        >
          {installing ? "Installing…" : "Install & Restart"}
        </button>
        <button
          onClick={onDismiss}
          aria-label="Dismiss update"
          className="text-muted-foreground hover:text-foreground transition-colors"
        >
          <X size={13} />
        </button>
      </div>
    </div>
  );
}

export function TopBar({
  onMobileMenu,
  onOpenPalette,
}: {
  onMobileMenu?: () => void;
  onOpenPalette?: () => void;
}) {
  const path = usePathname();
  const router = useRouter();
  const isRoot = path === "/";
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);

  // Listen for the `update-available` event emitted by the Rust updater check.
  // Only runs inside the Tauri shell; no-ops in browser dev mode.
  useEffect(() => {
    if (!nativeAvailable()) return;
    let unlisten: (() => void) | undefined;
    import("@tauri-apps/api/event").then(({ listen }) => {
      listen<UpdateInfo>("update-available", (event) => {
        setUpdateInfo(event.payload);
      }).then((fn) => {
        unlisten = fn;
      });
    });
    return () => unlisten?.();
  }, []);

  // When the window uses titleBarStyle:"overlay", macOS native traffic lights
  // are 72 px wide and sit inside the window frame. We reserve that space so
  // the back button doesn't clash with them.
  const trafficLightPad = nativeAvailable() ? "pl-[76px]" : "pl-4 lg:pl-6";

  return (
    <>
      {updateInfo && (
        <UpdateBanner info={updateInfo} onDismiss={() => setUpdateInfo(null)} />
      )}
      <header
        data-tauri-drag-region
        className={`h-14 shrink-0 border-b border-border bg-background/90 backdrop-blur-md flex items-center gap-2 pr-4 lg:pr-6 ${trafficLightPad}`}
      >
        {onMobileMenu ? (
          <button
            type="button"
            onClick={onMobileMenu}
            aria-label="Open navigation"
            className="grid size-8 place-items-center rounded-lg text-muted-foreground transition-colors hover:bg-muted hover:text-foreground lg:hidden"
          >
            <Menu className="size-4" aria-hidden />
          </button>
        ) : null}
        <button
          onClick={() => router.back()}
          aria-label="Go back"
          className={`grid size-7 place-items-center rounded-md text-muted-foreground hover:text-foreground hover:bg-accent transition-all duration-150 ${
            isRoot ? "opacity-0 pointer-events-none w-0 overflow-hidden" : "opacity-100"
          }`}
        >
          <ChevronLeft className="size-4" />
        </button>
        <Breadcrumb />
        {onOpenPalette ? (
          <button
            type="button"
            onClick={onOpenPalette}
            aria-label="Open command palette"
            className="ml-auto inline-flex h-8 items-center gap-2 rounded-lg border border-border bg-surface px-2.5 text-xs text-muted-foreground transition-colors hover:border-hairline-strong hover:text-foreground lg:hidden"
          >
            <Search className="size-3.5" aria-hidden />
            <span>Search</span>
          </button>
        ) : null}
      </header>
    </>
  );
}
