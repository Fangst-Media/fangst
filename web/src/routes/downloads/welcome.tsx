import { Link, useNavigate } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'
import { ApiKeyForm } from '../../components/downloads/ApiKeyForm'
import { type FoldersOutcome, FoldersStep } from '../../components/downloads/setup/FoldersStep'
import { PasswordStep } from '../../components/downloads/setup/PasswordStep'
import { ServerStep } from '../../components/downloads/setup/ServerStep'
import { useCompleteSetup, useSetupStatus } from '../../hooks/useSetup'
import { useApiKey } from '../../lib/dl-api'

const STEPS = ['Password', 'Folders', 'Usenet server', 'Done'] as const
type Step = (typeof STEPS)[number]

type Results = {
  password?: 'set' | 'skipped'
  folders?: FoldersOutcome
  servers?: number
}

function stepState(step: Step, results: Results): 'done' | 'skipped' | null {
  if (step === 'Password' && results.password !== undefined) {
    return results.password === 'set' ? 'done' : 'skipped'
  }
  if (step === 'Folders' && results.folders !== undefined) return 'done'
  if (step === 'Usenet server' && results.servers !== undefined) {
    return results.servers > 0 ? 'done' : 'skipped'
  }
  return null
}

function Progress({ current, results }: { current: Step; results: Results }) {
  return (
    <ol className="mb-6 flex flex-wrap gap-x-4 gap-y-1 text-sm" aria-label="Setup steps">
      {STEPS.map((step, i) => {
        const state = stepState(step, results)
        return (
          <li
            key={step}
            aria-current={step === current ? 'step' : undefined}
            className={
              step === current
                ? 'font-medium text-foreground'
                : state === 'done'
                  ? 'text-green-400'
                  : 'text-muted'
            }
          >
            {state === 'done' ? '✓' : `${i + 1}.`} {step}
            {state === 'skipped' && (
              <>
                <span className="sm:hidden"> –</span>
                <span className="hidden sm:inline"> (skipped)</span>
              </>
            )}
          </li>
        )
      })}
    </ol>
  )
}

function Card({
  title,
  onBack,
  children,
}: {
  title: string
  onBack?: () => void
  children: ReactNode
}) {
  return (
    <section aria-labelledby="setup-step" className="rounded-xl border border-border bg-card p-6">
      <div className="mb-4 flex items-center justify-between gap-4">
        <h2 id="setup-step" className="text-lg font-semibold text-foreground">
          {title}
        </h2>
        {onBack && (
          <button
            type="button"
            onClick={onBack}
            className="text-sm text-foreground/60 hover:text-foreground"
          >
            Back
          </button>
        )}
      </div>
      {children}
    </section>
  )
}

const link = 'text-accent underline-offset-2 hover:underline'

function Finish({ results }: { results: Results }) {
  const navigate = useNavigate()
  const complete = useCompleteSetup(() => navigate({ to: '/downloads' }))
  const servers = results.servers ?? 0
  return (
    <div className="space-y-4">
      <ul className="space-y-1 text-sm text-foreground/80">
        <li>
          Password: {results.password === 'set' ? 'set' : 'not set; sign in with the API key'}
        </li>
        <li className="break-all">
          Downloads folder: {results.folders?.downloadsPath ?? 'unchanged'}
        </li>
        <li className="break-all">Media folder: {results.folders?.mediaPath ?? 'none'}</li>
        <li>
          Usenet:{' '}
          {servers > 0
            ? `${servers} server${servers === 1 ? '' : 's'}`
            : 'no server yet; usenet jobs wait in the queue until you add one on the Servers page'}
        </li>
      </ul>
      {results.folders?.restartRequired && (
        <p className="break-words rounded-md border border-border bg-background/50 p-3 text-sm text-foreground/80">
          New downloads keep going to {results.folders.runningPath} until fangst-dl restarts (in
          Docker, restart the container). The media folder applies now.
        </p>
      )}
      <p className="text-sm text-muted">
        Sonarr and Radarr connect with the settings on the{' '}
        <Link to="/downloads/connection" className={link}>
          Connect
        </Link>{' '}
        page; seeding limits per category are on the{' '}
        <Link to="/downloads/categories" className={link}>
          Categories
        </Link>{' '}
        page.
      </p>
      {complete.error && (
        <p role="alert" className="text-sm text-red-400">
          {complete.error.message}
        </p>
      )}
      <button
        type="button"
        disabled={complete.isPending}
        onClick={() => complete.mutate()}
        className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90 disabled:opacity-50"
      >
        Finish setup
      </button>
    </div>
  )
}

/** First-run setup: the owner's password, the folders and an optional usenet server. */
export default function Welcome() {
  const apiKey = useApiKey()
  const status = useSetupStatus()
  const [step, setStep] = useState<Step | null>(null)
  const [results, setResults] = useState<Results>({})
  // Someone who already chose a password starts at the folders.
  const current: Step = step ?? (status.data?.owner_has_password ? 'Folders' : 'Password')
  const index = STEPS.indexOf(current)
  const back = index > 0 ? () => setStep(STEPS[index - 1] ?? 'Password') : undefined
  const record = (next: Step, change: Results) => {
    setResults((r) => ({ ...r, ...change }))
    setStep(next)
  }

  return (
    <div className="mx-auto max-w-2xl px-4 py-10 sm:px-6">
      <h1 className="text-2xl font-bold text-foreground">Set up Fangst</h1>
      <p className="mb-6 text-sm text-muted">
        A few settings before the first download. Everything here can be changed later.
      </p>
      {apiKey === null ? (
        <ApiKeyForm reason="Paste the FANGST_API_KEY value fangst-dl was started with. It is kept in this browser only." />
      ) : status.isPending ? (
        <p className="text-muted">Loading…</p>
      ) : (
        <>
          <Progress current={current} results={results} />
          {current === 'Password' && (
            <Card title="Choose a password">
              <PasswordStep
                onDone={(set) => record('Folders', { password: set ? 'set' : 'skipped' })}
              />
            </Card>
          )}
          {current === 'Folders' && (
            <Card title="Folders" onBack={back}>
              <FoldersStep onDone={(folders) => record('Usenet server', { folders })} />
            </Card>
          )}
          {current === 'Usenet server' && (
            <Card title="Usenet server" onBack={back}>
              <ServerStep onDone={(servers) => record('Done', { servers })} />
            </Card>
          )}
          {current === 'Done' && (
            <Card title="Done" onBack={back}>
              <Finish results={results} />
            </Card>
          )}
        </>
      )}
    </div>
  )
}
