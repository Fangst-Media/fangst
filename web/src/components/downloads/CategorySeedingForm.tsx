import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useId, useState } from 'react'
import type { CategorySeedingDto } from '../../api-dl'
import { resetCategorySeeding, setCategorySeeding } from '../../api-dl'
import { unwrap } from '../../lib/dl-api'
import { serverKeys } from '../../lib/dl-servers'

const SECONDS_PER_HOUR = 3600

const input =
  'mt-1 w-28 rounded-md border border-border bg-background px-3 py-2 text-sm focus:border-accent focus:outline-none'

/** An empty field is no limit of that kind. */
function parseLimit(text: string): number | null {
  if (text.trim() === '') return null
  const value = Number(text)
  return Number.isFinite(value) && value >= 0 ? value : Number.NaN
}

function hours(seconds: number | null | undefined): string {
  return seconds === null || seconds === undefined ? '' : String(seconds / SECONDS_PER_HOUR)
}

export function CategorySeedingForm({ seeding }: { seeding: CategorySeedingDto }) {
  const queryClient = useQueryClient()
  const name = seeding.category
  // Category names may hold spaces, which an element id can't.
  const id = useId()
  const [ratio, setRatio] = useState(
    seeding.limits.ratio === null ? '' : String(seeding.limits.ratio)
  )
  const [time, setTime] = useState(hours(seeding.limits.seed_time_secs))
  const ratioValue = parseLimit(ratio)
  const hoursValue = parseLimit(time)
  const valid = !Number.isNaN(ratioValue) && !Number.isNaN(hoursValue)
  const changed =
    ratio !== (seeding.limits.ratio === null ? '' : String(seeding.limits.ratio)) ||
    time !== hours(seeding.limits.seed_time_secs)

  const stored = (result: CategorySeedingDto) => {
    queryClient.setQueryData(serverKeys.seeding(name), result)
    setRatio(result.limits.ratio === null ? '' : String(result.limits.ratio))
    setTime(hours(result.limits.seed_time_secs))
  }
  const save = useMutation({
    mutationFn: async () =>
      unwrap(
        await setCategorySeeding({
          path: { name },
          body: {
            ratio: ratioValue,
            seed_time_secs: hoursValue === null ? null : Math.round(hoursValue * SECONDS_PER_HOUR),
          },
        }),
        'Category'
      ),
    onSuccess: stored,
  })
  const reset = useMutation({
    mutationFn: async () => unwrap(await resetCategorySeeding({ path: { name } }), 'Category'),
    onSuccess: stored,
  })
  const error = save.error ?? reset.error
  // Values the category only inherits are greyed, so they don't read as set on this category.
  const tone = seeding.custom ? 'text-foreground' : 'text-foreground/50'

  return (
    <form
      className="flex flex-col gap-3 sm:flex-row sm:flex-wrap sm:items-end"
      onSubmit={(event) => {
        event.preventDefault()
        if (valid) save.mutate()
      }}
    >
      <div>
        <label htmlFor={`${id}-ratio`} className="block text-sm text-foreground">
          Ratio
        </label>
        <input
          id={`${id}-ratio`}
          inputMode="decimal"
          placeholder="no limit"
          value={ratio}
          onChange={(e) => setRatio(e.target.value)}
          className={`${input} ${tone}`}
        />
      </div>
      <div>
        <label htmlFor={`${id}-time`} className="block text-sm text-foreground">
          Seed time (hours)
        </label>
        <input
          id={`${id}-time`}
          inputMode="decimal"
          placeholder="no limit"
          value={time}
          onChange={(e) => setTime(e.target.value)}
          className={`${input} ${tone}`}
        />
      </div>
      <div className="flex items-center gap-2">
        <button
          type="submit"
          aria-label={`Save limits for ${name}`}
          disabled={!valid || !changed || save.isPending}
          className="rounded-md bg-accent px-3 py-2 text-sm font-medium text-white hover:bg-accent/90 disabled:opacity-50"
        >
          Save
        </button>
        {seeding.custom && (
          <button
            type="button"
            aria-label={`Use the defaults for ${name}`}
            disabled={reset.isPending}
            onClick={() => reset.mutate()}
            className="rounded-md border border-border px-3 py-2 text-sm text-foreground hover:bg-card disabled:opacity-50"
          >
            Use defaults
          </button>
        )}
      </div>
      {!valid && (
        <p role="alert" className="text-xs text-red-400">
          Limits are numbers of 0 or more; leave a field empty for no limit.
        </p>
      )}
      {error && (
        <p role="alert" className="text-xs text-red-400">
          {error.message}
        </p>
      )}
    </form>
  )
}
