import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import type { FolderCheckResult, FolderStatus, FoldersDto } from '../../../api-dl'
import { checkFolders, getFolders, saveFolders } from '../../../api-dl'
import { setupKeys } from '../../../hooks/useSetup'
import { unwrap } from '../../../lib/dl-api'

const input =
  'mt-1 w-full rounded-md border border-border bg-background px-3 py-2 text-sm text-foreground focus:border-accent focus:outline-none disabled:opacity-60'

function FolderLine({ label, folder }: { label: string; folder: FolderStatus }) {
  return (
    <li className={`min-w-0 ${folder.writable ? 'text-foreground/80' : 'text-red-400'}`}>
      {label}: <span className="break-all font-mono">{folder.path}</span>{' '}
      {folder.writable
        ? folder.created
          ? '(created, writable)'
          : '(writable)'
        : `(${folder.problem ?? 'not writable'})`}
    </li>
  )
}

function CheckResult({ result }: { result: FolderCheckResult }) {
  return (
    <div className="rounded-md border border-border bg-background/50 p-3 text-sm">
      <ul className="space-y-1">
        <FolderLine label="Downloads" folder={result.downloads} />
        {result.media && <FolderLine label="Media" folder={result.media} />}
      </ul>
      {result.hardlinks === true && (
        <p className="mt-2 text-green-400">
          Hardlinks work: finished downloads move into the library instantly, without using extra
          space.
        </p>
      )}
      {result.hardlinks === false && (
        <p className="mt-2 text-amber-400">
          Hardlinks don't work between these folders, so every import is a full copy.{' '}
          <span className="break-words text-foreground/70">{result.hardlink_problem}</span>
        </p>
      )}
    </div>
  )
}

export type FoldersOutcome = {
  restartRequired: boolean
  downloadsPath: string
  /** The folder this run keeps downloading into until a restart. */
  runningPath: string
  mediaPath: string | null
}

function Form({
  current,
  onDone,
}: {
  current: FoldersDto
  onDone: (outcome: FoldersOutcome) => void
}) {
  const queryClient = useQueryClient()
  const [downloads, setDownloads] = useState(current.downloads)
  const [media, setMedia] = useState(current.media ?? '')
  const body = { downloads: downloads.trim(), media: media.trim() === '' ? null : media.trim() }
  const check = useMutation({
    mutationFn: async () => unwrap(await checkFolders({ body }), 'Folders'),
  })
  const save = useMutation({
    mutationFn: async () => unwrap(await saveFolders({ body }), 'Folders'),
    onSuccess: (saved) => {
      queryClient.setQueryData(setupKeys.folders, saved)
      onDone({
        restartRequired: saved.restart_required,
        downloadsPath: saved.downloads_path,
        runningPath: saved.running_downloads_path,
        mediaPath: saved.media_path ?? null,
      })
    },
  })
  // A result for other folders than the fields show would read as a check of what gets saved.
  const edit = (apply: () => void) => {
    apply()
    check.reset()
  }
  const locked = (key: string) => current.locked.includes(key)
  const error = check.error ?? save.error

  return (
    <div className="space-y-4">
      <div>
        <label htmlFor="setup-downloads" className="block text-sm font-medium text-foreground">
          Downloads folder
        </label>
        <input
          id="setup-downloads"
          value={downloads}
          disabled={locked('folders.downloads')}
          onChange={(e) => edit(() => setDownloads(e.target.value))}
          aria-describedby="setup-downloads-hint"
          className={input}
        />
        <p id="setup-downloads-hint" className="mt-1 break-all text-xs text-muted">
          {locked('folders.downloads')
            ? 'Fixed: set by an environment variable or flag.'
            : `Where downloads go, relative to the data folder. In use: ${current.downloads_path}`}
        </p>
      </div>
      <div>
        <label htmlFor="setup-media" className="block text-sm font-medium text-foreground">
          Media folder
        </label>
        <input
          id="setup-media"
          value={media}
          placeholder="/media"
          disabled={locked('folders.media')}
          onChange={(e) => edit(() => setMedia(e.target.value))}
          className={input}
          aria-describedby="setup-media-hint"
        />
        <p id="setup-media-hint" className="mt-1 text-xs text-muted">
          Optional: your library, where Sonarr and Radarr put finished downloads. Checked so imports
          can use hardlinks.
        </p>
      </div>
      {check.data && <CheckResult result={check.data} />}
      {error && (
        <p role="alert" className="text-sm text-red-400">
          {error.message}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          disabled={body.downloads === '' || check.isPending}
          onClick={() => check.mutate()}
          className="rounded-md border border-border px-4 py-2 text-sm text-foreground hover:bg-card disabled:opacity-50"
        >
          Check folders
        </button>
        <button
          type="button"
          disabled={body.downloads === '' || save.isPending}
          onClick={() => save.mutate()}
          className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90 disabled:opacity-50"
        >
          Save and continue
        </button>
      </div>
    </div>
  )
}

export function FoldersStep({ onDone }: { onDone: (outcome: FoldersOutcome) => void }) {
  const folders = useQuery({
    queryKey: setupKeys.folders,
    queryFn: async () => unwrap(await getFolders(), 'Folders'),
  })
  if (folders.isPending) return <p className="text-muted">Loading folders…</p>
  if (folders.error) {
    return (
      <p role="alert" className="text-red-400">
        {folders.error.message}
      </p>
    )
  }
  return <Form current={folders.data} onDone={onDone} />
}
