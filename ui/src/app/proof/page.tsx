"use client";

import { useEffect } from "react";
import { ProofView } from "@valori/studio";
import { useProof } from "@/lib/hooks/useProof";
import { useHealth } from "@/lib/hooks/useHealth";
import { markProofViewed } from "@/lib/onboarding";
import { ProofExport } from "@/components/proof/ProofExport";
import { ReceiptCard } from "@/components/proof/ReceiptCard";
import { LOCAL_CONNECTION_PROJECT_ID } from "@/lib/local-runtime/transport";
import { PageHeader } from "@/components/ui/page-header";
import { StatusBadge } from "@/components/ui/status-badge";

export default function DashboardPage() {
  const { hash } = useProof();
  const { chainHeight } = useHealth();

  useEffect(() => { if (hash) markProofViewed(); }, [hash]);

  return (
    <div className="container-page flex flex-col gap-6">
      <PageHeader
        title="Proof Dashboard"
        subtitle="Live BLAKE3 state hash — updates on every committed event"
        actions={
          <StatusBadge tone="info" pulse>
            live · 2s
          </StatusBadge>
        }
      />

      <ProofView
        projectId={LOCAL_CONNECTION_PROJECT_ID}
        nodeUrl="http://localhost:3000"
        receiptCard={<ReceiptCard />}
        exportActions={<ProofExport hash={hash} chainHeight={chainHeight} />}
      />
    </div>
  );
}
