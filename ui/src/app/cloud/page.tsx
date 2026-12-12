import { createClient } from '@/utils/supabase/server'
import { getAuthedUser, getCurrentMembership } from '@/utils/supabase/dal'
import { redirect } from 'next/navigation'
import { CreateProjectDialog } from './CreateProjectDialog'
import { CloudProjectsClient } from './CloudProjectsClient'

export default async function DashboardPage() {
    const supabase = await createClient()
    const user = await getAuthedUser()

    if (!user) {
        redirect('/login')
    }

    const name = user.user_metadata.full_name || user.user_metadata.name || user.email?.split('@')[0] || 'User'

    // Every user has at least a personal org (see supabase/migrations —
    // handle_new_user trigger). Org switching isn't built yet, so this
    // dashboard always shows the first org the user is a member of.
    const membership = await getCurrentMembership()

    if (!membership) {
        // Should be unreachable — the signup trigger always creates one —
        // but a defunct/pre-trigger account could hit this.
        return (
            <div className="min-h-screen flex items-center justify-center p-4">
                <p className="text-muted-foreground">
                    No organization found for this account. If you signed up before 2026-07-21, contact support.
                </p>
            </div>
        )
    }

    const org = membership.organizations

    const apiUrl = process.env.VALORI_CLOUD_API_URL ?? 'http://localhost:8787'

    const [{ data: projects }, { data: subscription }, { count: activeProjectCount }, freeProjectLimit] = await Promise.all([
        supabase
            .from('projects')
            .select('*')
            .eq('org_id', org.id)
            .neq('status', 'deleted')
            .neq('status', 'archived')
            .order('created_at', { ascending: false }),
        supabase.from('subscriptions').select('*').eq('org_id', org.id).single(),
        // Matches the backend's own count in check_free_plan_limit (non-deleted,
        // includes archived) — used only to decide whether to gray out "New
        // Project" before the user hits the 409 the backend would return anyway.
        supabase
            .from('projects')
            .select('id', { count: 'exact', head: true })
            .eq('org_id', org.id)
            .neq('status', 'deleted'),
        // Fail open (treat as "no limit known") if the backend is unreachable —
        // the backend still enforces the real limit server-side regardless.
        fetch(`${apiUrl}/v1/settings/public`, { cache: 'no-store' })
            .then((r) => (r.ok ? r.json() : null))
            .then((s: { free_project_limit?: number } | null) => s?.free_project_limit ?? null)
            .catch(() => null),
    ])

    const isFreePlan = (subscription?.plan ?? 'free') === 'free'
    const atProjectLimit = isFreePlan && freeProjectLimit != null && (activeProjectCount ?? 0) >= freeProjectLimit

    return (
        <div className="container-page py-8 space-y-6">
            <div className="flex items-center justify-between flex-wrap gap-4 border-b border-border pb-6">
                <div>
                    <h1 className="font-display text-2xl font-semibold tracking-tight text-foreground">
                        Welcome back, {name}
                    </h1>
                    <p className="text-sm text-muted-foreground mt-1">
                        {org.name}
                        <span className="mx-2 text-border">·</span>
                        <span className="uppercase tracking-widest text-xs font-mono">{subscription?.plan ?? 'free'} plan</span>
                    </p>
                </div>
                <CreateProjectDialog orgId={org.id} atLimit={atProjectLimit} />
            </div>

                <CloudProjectsClient
                    projects={(projects ?? []).map(p => ({
                        id: p.id,
                        name: p.name,
                        region: p.region,
                        dim: p.dim,
                        index_type: p.index_type,
                        status: p.status,
                        node_url: p.node_url ?? null,
                        replication: p.replication ?? 1,
                    }))}
                    orgId={org.id}
                />
        </div>
    )
}
