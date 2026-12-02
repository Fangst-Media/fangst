import { useState } from 'react'
import type { ServerDto } from '../../api-dl'
import { ServerForm } from '../../components/downloads/ServerForm'
import { useDeleteServer, useServers } from '../../hooks/useServers'

const BADGE_TONES = {
  muted: 'bg-foreground/10 text-foreground/70',
  info: 'bg-sky-500/15 text-sky-300',
} as const

function Badge({ tone, children }: { tone: keyof typeof BADGE_TONES; children: string }) {
  return (
    <span
      className={`ml-2 rounded-full px-2 py-0.5 align-middle text-xs font-medium ${BADGE_TONES[tone]}`}
    >
      {children}
    </span>
  )
}

function ServerRow({ server, onEdit }: { server: ServerDto; onEdit: () => void }) {
  const remove = useDeleteServer()
  const [confirming, setConfirming] = useState(false)
  return (
    <li className="flex flex-col gap-2 rounded-lg border border-border bg-card/50 p-4 sm:flex-row sm:items-center sm:justify-between">
      <div className={`min-w-0 ${server.enabled ? '' : 'opacity-60'}`}>
        <p className="font-medium text-foreground">
          {server.name}
          {!server.enabled && <Badge tone="muted">Disabled</Badge>}
          {server.backfill && <Badge tone="info">Backfill</Badge>}
        </p>
        <p className="text-sm break-words text-muted">
          {server.host}:{server.port} · {server.tls ? 'TLS' : 'no TLS'} · {server.connections}{' '}
          connections · priority {server.priority}
          {server.username ? ` · user ${server.username}` : ''}
          {server.has_password ? ' · password saved' : ''}
        </p>
        {remove.error && (
          <p role="alert" className="mt-1 text-xs text-red-400">
            {remove.error.message}
          </p>
        )}
      </div>
      <div className="flex shrink-0 gap-2">
        <button
          type="button"
          onClick={onEdit}
          className="rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-card"
        >
          Edit
        </button>
        {confirming ? (
          <>
            <button
              type="button"
              disabled={remove.isPending}
              onClick={() => remove.mutate(server.id)}
              className="rounded-md bg-red-500 px-3 py-1.5 text-sm font-medium text-white hover:bg-red-500/90 disabled:opacity-50"
            >
              Delete {server.name}
            </button>
            <button
              type="button"
              onClick={() => setConfirming(false)}
              className="px-3 py-1.5 text-sm text-foreground/60 hover:text-foreground"
            >
              Keep
            </button>
          </>
        ) : (
          <button
            type="button"
            onClick={() => setConfirming(true)}
            className="rounded-md border border-border px-3 py-1.5 text-sm text-red-400 hover:bg-card"
          >
            Delete
          </button>
        )}
      </div>
    </li>
  )
}

export default function Servers() {
  const servers = useServers()
  // `null` is the add form, a number the server being edited.
  const [editing, setEditing] = useState<number | null | undefined>(undefined)
  const close = () => setEditing(undefined)

  return (
    <section aria-labelledby="servers-heading" className="space-y-6">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div>
          <h1 id="servers-heading" className="text-2xl font-bold text-foreground">
            Usenet servers
          </h1>
          <p className="text-sm text-muted">
            Each server is tested before it is saved. Changes apply to the next job; a running job
            keeps its servers.
          </p>
        </div>
        {editing === undefined && (
          <button
            type="button"
            onClick={() => setEditing(null)}
            className="shrink-0 self-start rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90"
          >
            Add server
          </button>
        )}
      </div>
      {editing === null && <ServerForm server={null} onSaved={close} onCancel={close} />}
      {servers.isPending && <p className="text-muted">Loading servers…</p>}
      {servers.error && (
        <p role="alert" className="text-red-400">
          {servers.error.message}
        </p>
      )}
      {servers.data?.length === 0 && editing === undefined && (
        <p className="rounded-lg border border-dashed border-border p-6 text-center text-muted">
          No usenet server yet. Usenet jobs wait in the queue until you add one.
        </p>
      )}
      {servers.data && servers.data.length > 0 && (
        <ul className="space-y-3">
          {servers.data.map((server) =>
            editing === server.id ? (
              <li key={server.id}>
                <ServerForm server={server} onSaved={close} onCancel={close} />
              </li>
            ) : (
              <ServerRow key={server.id} server={server} onEdit={() => setEditing(server.id)} />
            )
          )}
        </ul>
      )}
    </section>
  )
}
