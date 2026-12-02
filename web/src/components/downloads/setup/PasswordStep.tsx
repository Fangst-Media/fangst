import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { changePassword } from '../../../api-dl'
import { setupKeys } from '../../../hooks/useSetup'
import { ensureOk } from '../../../lib/dl-api'

/** The daemon refuses shorter passwords; checked here too so the message comes before sending. */
const MIN_PASSWORD_CHARS = 12

const input =
  'mt-1 w-full rounded-md border border-border bg-background px-3 py-2 text-sm text-foreground focus:border-accent focus:outline-none'

/** `onDone` gets whether a password was set. */
export function PasswordStep({ onDone }: { onDone: (set: boolean) => void }) {
  const queryClient = useQueryClient()
  const [password, setPassword] = useState('')
  const [repeat, setRepeat] = useState('')
  const tooShort = password.length > 0 && [...password].length < MIN_PASSWORD_CHARS
  const mismatch = repeat.length > 0 && repeat !== password
  const problem = tooShort || mismatch
  const save = useMutation({
    mutationFn: async () =>
      ensureOk(await changePassword({ body: { new_password: password } }), 'Password'),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: setupKeys.status })
      onDone(true)
    },
  })

  return (
    <form
      className="space-y-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!problem && password !== '' && repeat === password) save.mutate()
      }}
    >
      <p className="text-sm text-muted">
        A password lets you sign in to the web UI without the API key. You can also skip this and
        keep using the key.
      </p>
      <div>
        <label htmlFor="setup-password" className="block text-sm font-medium text-foreground">
          Owner password
        </label>
        <input
          id="setup-password"
          type="password"
          autoComplete="new-password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          aria-describedby="setup-password-hint"
          className={input}
        />
        <p
          id="setup-password-hint"
          className={`mt-1 text-xs ${tooShort ? 'text-red-400' : 'text-muted'}`}
        >
          At least {MIN_PASSWORD_CHARS} characters.
        </p>
      </div>
      <div>
        <label
          htmlFor="setup-password-repeat"
          className="block text-sm font-medium text-foreground"
        >
          Repeat password
        </label>
        <input
          id="setup-password-repeat"
          type="password"
          autoComplete="new-password"
          value={repeat}
          onChange={(e) => setRepeat(e.target.value)}
          className={input}
        />
      </div>
      {mismatch && (
        <p role="alert" className="text-sm text-red-400">
          The passwords don't match.
        </p>
      )}
      {save.error && (
        <p role="alert" className="text-sm text-red-400">
          {save.error.message}
        </p>
      )}
      <div className="flex gap-2">
        <button
          type="submit"
          disabled={problem || password === '' || repeat !== password || save.isPending}
          className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90 disabled:opacity-50"
        >
          Set password
        </button>
        <button
          type="button"
          onClick={() => onDone(false)}
          className="px-4 py-2 text-sm text-foreground/60 hover:text-foreground"
        >
          Skip
        </button>
      </div>
    </form>
  )
}
