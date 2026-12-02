import { type ReactNode, useState } from 'react'
import type { ServerDto } from '../../api-dl'
import { useSaveServer } from '../../hooks/useServers'
import {
  NEW_SERVER,
  type ServerFormValues,
  ServerTestFailedError,
  formValues,
} from '../../lib/dl-servers'

const input =
  'mt-1 w-full rounded-md border border-border bg-background px-3 py-2 text-sm text-foreground focus:border-accent focus:outline-none'

function Field({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div>
      <label htmlFor={id} className="block text-sm font-medium text-foreground">
        {label}
      </label>
      {children}
    </div>
  )
}

function Check(props: {
  id: string
  label: string
  checked: boolean
  onChange: (v: boolean) => void
}) {
  return (
    <label htmlFor={props.id} className="flex items-center gap-2 text-sm text-foreground">
      <input
        id={props.id}
        type="checkbox"
        checked={props.checked}
        onChange={(event) => props.onChange(event.target.checked)}
        className="h-4 w-4 accent-accent"
      />
      {props.label}
    </label>
  )
}

type Props = {
  /** `null` adds a new server. */
  server: ServerDto | null
  onSaved: (server: ServerDto) => void
  onCancel: () => void
}

export function ServerForm({ server, onSaved, onCancel }: Props) {
  const [values, setValues] = useState<ServerFormValues>(
    server === null ? NEW_SERVER : formValues(server)
  )
  const save = useSaveServer(onSaved)
  const set = <K extends keyof ServerFormValues>(key: K, value: ServerFormValues[K]) =>
    setValues((current) => ({ ...current, [key]: value }))
  const submit = (skipTest: boolean) => save.mutate({ id: server?.id ?? null, values, skipTest })
  const failure = save.error instanceof ServerTestFailedError ? save.error.result : null
  const prefix = `server-${server?.id ?? 'new'}`

  return (
    <form
      aria-labelledby={`${prefix}-heading`}
      className="space-y-4 rounded-lg border border-border bg-card/50 p-4"
      onSubmit={(event) => {
        event.preventDefault()
        submit(false)
      }}
    >
      <h2 id={`${prefix}-heading`} className="text-lg font-semibold text-foreground">
        {server === null ? 'Add server' : `Edit ${server.name}`}
      </h2>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field id={`${prefix}-host`} label="Host">
          <input
            id={`${prefix}-host`}
            required
            autoComplete="off"
            spellCheck={false}
            placeholder="news.example.com"
            value={values.host}
            onChange={(e) => set('host', e.target.value)}
            className={input}
          />
        </Field>
        <Field id={`${prefix}-name`} label="Name">
          <input
            id={`${prefix}-name`}
            placeholder="Shown in job timelines; empty uses the host"
            value={values.name}
            onChange={(e) => set('name', e.target.value)}
            className={input}
          />
        </Field>
        <Field id={`${prefix}-port`} label="Port">
          <input
            id={`${prefix}-port`}
            type="number"
            min={1}
            max={65535}
            required
            value={values.port}
            onChange={(e) => set('port', e.target.valueAsNumber)}
            className={input}
          />
        </Field>
        <Field id={`${prefix}-connections`} label="Connections">
          <input
            id={`${prefix}-connections`}
            type="number"
            min={1}
            max={100}
            required
            value={values.connections}
            onChange={(e) => set('connections', e.target.valueAsNumber)}
            className={input}
          />
        </Field>
        <Field id={`${prefix}-username`} label="Username">
          <input
            id={`${prefix}-username`}
            autoComplete="off"
            value={values.username}
            onChange={(e) => set('username', e.target.value)}
            className={input}
          />
        </Field>
        <Field id={`${prefix}-password`} label="Password">
          <input
            id={`${prefix}-password`}
            type="password"
            autoComplete="new-password"
            placeholder={server?.has_password ? 'Leave empty to keep the saved password' : ''}
            value={values.password}
            disabled={values.clearPassword}
            onChange={(e) => set('password', e.target.value)}
            className={input}
          />
        </Field>
        <Field id={`${prefix}-priority`} label="Priority">
          <input
            id={`${prefix}-priority`}
            type="number"
            value={values.priority}
            onChange={(e) => set('priority', e.target.valueAsNumber)}
            className={input}
          />
          <p className="mt-1 text-xs text-muted">Lower numbers are tried first.</p>
        </Field>
      </div>
      <div className="flex flex-wrap gap-x-6 gap-y-2">
        <Check
          id={`${prefix}-tls`}
          label="TLS"
          checked={values.tls}
          onChange={(v) => set('tls', v)}
        />
        <Check
          id={`${prefix}-backfill`}
          label="Backfill: only for articles the other servers miss"
          checked={values.backfill}
          onChange={(v) => set('backfill', v)}
        />
        <Check
          id={`${prefix}-enabled`}
          label="Enabled"
          checked={values.enabled}
          onChange={(v) => set('enabled', v)}
        />
        {server?.has_password && (
          <Check
            id={`${prefix}-clear`}
            label="Remove the saved password"
            checked={values.clearPassword}
            onChange={(v) => set('clearPassword', v)}
          />
        )}
      </div>
      {save.error && (
        <div role="alert" className="rounded-md border border-red-400/40 bg-red-400/10 p-3 text-sm">
          {failure === null ? (
            <p className="text-red-400">{save.error.message}</p>
          ) : (
            <>
              <p className="font-medium text-red-400">Connection test failed</p>
              <p className="mt-1 text-foreground/80">{failure.message}</p>
            </>
          )}
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="submit"
          disabled={save.isPending}
          className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90 disabled:opacity-50"
        >
          {save.isPending ? 'Testing…' : 'Test and save'}
        </button>
        {failure !== null && (
          <button
            type="button"
            disabled={save.isPending}
            onClick={() => submit(true)}
            className="rounded-md border border-border px-4 py-2 text-sm text-foreground hover:bg-card disabled:opacity-50"
          >
            Save without testing
          </button>
        )}
        <button
          type="button"
          onClick={onCancel}
          className="px-4 py-2 text-sm text-foreground/60 hover:text-foreground"
        >
          Cancel
        </button>
      </div>
    </form>
  )
}
