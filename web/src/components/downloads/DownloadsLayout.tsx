import { Link, Navigate } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'
import { type EventsStatus, useJobEvents } from '../../hooks/useJobEvents'
import { useSetupStatus } from '../../hooks/useSetup'
import { setApiKey, useApiKey } from '../../lib/dl-api'
import { ApiKeyForm } from './ApiKeyForm'

const eventsLabel: Record<EventsStatus, { label: string; dot: string }> = {
  connecting: { label: 'Connecting', dot: 'bg-yellow-400 animate-pulse' },
  live: { label: 'Live', dot: 'bg-green-400' },
  offline: { label: 'Offline', dot: 'bg-red-400' },
}

const SETTINGS_LINKS = [
  { to: '/downloads/servers', label: 'Servers' },
  { to: '/downloads/categories', label: 'Categories' },
  { to: '/downloads/connection', label: 'Connect' },
] as const

/**
 * Shell for the download daemon pages. It does not use the old app's auth or connection
 * check, since the daemon is a separate service with its own API key.
 */
export function DownloadsLayout({ children }: { children: ReactNode }) {
  const apiKey = useApiKey()
  const events = useJobEvents(apiKey)
  const [editingKey, setEditingKey] = useState(false)
  const status = eventsLabel[events]
  const setup = useSetupStatus()

  if (setup.data?.completed === false) return <Navigate to="/downloads/welcome" />
  // Shown before the status is known, the queue would flash up before the setup replaces it.
  if (setup.isPending) return null

  return (
    <div className="min-h-screen bg-background">
      <header className="border-b border-border bg-card/50">
        <nav className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3 sm:px-6">
          <div className="flex min-w-0 items-center gap-x-4 overflow-x-auto whitespace-nowrap sm:gap-x-6">
            <Link to="/downloads" className="text-xl font-bold text-accent">
              Fangst
            </Link>
            <Link
              to="/downloads"
              className="text-sm font-medium text-foreground/60 hover:text-foreground"
              activeProps={{ className: 'text-foreground' }}
              activeOptions={{ exact: true }}
            >
              Queue
            </Link>
            {SETTINGS_LINKS.map(({ to, label }) => (
              <Link
                key={to}
                to={to}
                className="text-sm font-medium text-foreground/60 hover:text-foreground"
                activeProps={{ className: 'text-foreground' }}
              >
                {label}
              </Link>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 whitespace-nowrap">
            {apiKey !== null && (
              <span className="flex items-center gap-2 text-xs text-muted" data-testid="events">
                <span className={`h-2 w-2 rounded-full ${status.dot}`} />
                {status.label}
              </span>
            )}
            {apiKey !== null && (
              <>
                <button
                  type="button"
                  onClick={() => setEditingKey(true)}
                  className="text-sm text-foreground/60 hover:text-foreground"
                >
                  Change key
                </button>
                <button
                  type="button"
                  onClick={() => setApiKey(null)}
                  className="text-sm text-foreground/60 hover:text-foreground"
                >
                  Forget key
                </button>
              </>
            )}
          </div>
        </nav>
      </header>
      <main className="mx-auto max-w-7xl px-4 py-8 sm:px-6">
        {apiKey === null ? (
          <ApiKeyForm />
        ) : editingKey ? (
          <ApiKeyForm onDone={() => setEditingKey(false)} />
        ) : (
          children
        )}
      </main>
    </div>
  )
}
