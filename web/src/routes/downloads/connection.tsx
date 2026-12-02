import { useQuery } from '@tanstack/react-query'
import type { ConnectionDto } from '../../api-dl'
import { connection } from '../../api-dl'
import { unwrap } from '../../lib/dl-api'
import { serverKeys } from '../../lib/dl-servers'

type Client = {
  id: string
  name: string
  /** What the client's download-client settings ask for, besides host, port and category. */
  credentials: [string, string][]
}

// Field names as Sonarr and Radarr label them in their download client settings.
const CLIENTS: Client[] = [
  {
    id: 'adapter-sabnzbd',
    name: 'SABnzbd',
    credentials: [
      ['API Key', 'one of your Fangst API keys, such as the FANGST_API_KEY the daemon runs with'],
      ['Username and Password', 'leave empty'],
    ],
  },
  {
    id: 'adapter-qbittorrent',
    name: 'qBittorrent',
    credentials: [
      ['Username', 'your Fangst user name'],
      ['Password', 'your Fangst password, or one of your Fangst API keys'],
    ],
  },
]

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="grid grid-cols-[10rem_1fr] gap-2 py-1.5 text-sm">
      <dt className="text-muted">{label}</dt>
      <dd className="break-words font-mono text-foreground">{value}</dd>
    </div>
  )
}

function ClientCard({ client, details }: { client: Client; details: ConnectionDto }) {
  const adapter = details.adapters.find((a) => a.id === client.id)
  const headingId = `connect-${client.id}`
  return (
    <section aria-labelledby={headingId} className="rounded-lg border border-border bg-card/50 p-4">
      <h2 id={headingId} className="text-lg font-semibold text-foreground">
        {client.name}
      </h2>
      {adapter === undefined ? (
        <p className="mt-2 text-sm text-muted">
          Off. Start the daemon with{' '}
          <code className="whitespace-nowrap rounded bg-foreground/10 px-1.5 py-0.5 text-foreground">
            --enable {client.id}
          </code>{' '}
          to let clients connect as if Fangst were {client.name}.
        </p>
      ) : (
        <dl className="mt-2 divide-y divide-border">
          <Row label="Host" value={window.location.hostname} />
          <Row
            label="Port"
            value={
              details.port === null || details.port === undefined
                ? 'the daemon’s port'
                : String(details.port)
            }
          />
          <Row label="URL Base" value="leave empty" />
          {client.credentials.map(([label, value]) => (
            <Row key={label} label={label} value={value} />
          ))}
          <Row
            label="Category"
            value={
              details.categories.length === 0
                ? 'any name; it is created on first use'
                : details.categories.join(', ')
            }
          />
        </dl>
      )}
    </section>
  )
}

export default function Connection() {
  const details = useQuery({
    queryKey: serverKeys.connection,
    queryFn: async () => unwrap(await connection(), 'Connection details'),
  })
  return (
    <section aria-labelledby="connection-heading" className="space-y-6">
      <div>
        <h1 id="connection-heading" className="text-2xl font-bold text-foreground">
          Connect Sonarr and Radarr
        </h1>
        <p className="text-sm text-muted">
          Add Fangst as a download client with these settings. The host shown is the name this page
          was opened with; use the name or address the client reaches this machine by. Where a key
          is asked for, use the API key the daemon was started with (FANGST_API_KEY). Fangst keeps
          only a hash of keys, so it can't show them here.
        </p>
      </div>
      {details.isPending && <p className="text-muted">Loading…</p>}
      {details.error && (
        <p role="alert" className="text-red-400">
          {details.error.message}
        </p>
      )}
      {details.data && (
        <div className="grid gap-4 lg:grid-cols-2">
          {CLIENTS.map((client) => (
            <ClientCard key={client.id} client={client} details={details.data} />
          ))}
        </div>
      )}
    </section>
  )
}
