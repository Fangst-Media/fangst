import { useState } from 'react'
import { useServers } from '../../../hooks/useServers'
import { ServerForm } from '../ServerForm'

/** `onDone` gets how many servers are set up. */
export function ServerStep({ onDone }: { onDone: (servers: number) => void }) {
  const servers = useServers()
  const [adding, setAdding] = useState(false)
  const count = servers.data?.length ?? 0

  return (
    <div className="space-y-4">
      <p className="text-sm text-muted">
        Usenet jobs need a server; torrents don't. You can add servers later on the Servers page.
      </p>
      {count > 0 && (
        <p className="text-sm text-green-400">
          {count === 1 ? '1 server is' : `${count} servers are`} set up:{' '}
          {servers.data?.map((s) => s.name).join(', ')}.
        </p>
      )}
      {adding ? (
        <ServerForm
          server={null}
          onSaved={() => setAdding(false)}
          onCancel={() => setAdding(false)}
        />
      ) : (
        <div className="flex gap-2">
          <button
            type="button"
            onClick={() => setAdding(true)}
            className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90"
          >
            Add a server
          </button>
          <button
            type="button"
            onClick={() => onDone(count)}
            className="px-4 py-2 text-sm text-foreground/60 hover:text-foreground"
          >
            {count > 0 ? 'Continue' : 'Skip for now'}
          </button>
        </div>
      )}
    </div>
  )
}
