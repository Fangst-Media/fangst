import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { createCategory, getCategorySeeding, listCategories } from '../../api-dl'
import { CategorySeedingForm } from '../../components/downloads/CategorySeedingForm'
import { ensureOk, unwrap } from '../../lib/dl-api'
import { serverKeys } from '../../lib/dl-servers'

function CategoryRow({ name }: { name: string }) {
  const seeding = useQuery({
    queryKey: serverKeys.seeding(name),
    queryFn: async () => unwrap(await getCategorySeeding({ path: { name } }), 'Category'),
  })
  return (
    <li className="rounded-lg border border-border bg-card/50 p-4">
      <h2 className="mb-2 font-medium text-foreground">
        {name}
        {seeding.data && (
          <span
            className={`ml-2 rounded-full px-2 py-0.5 align-middle text-xs font-medium ${
              seeding.data.custom
                ? 'bg-sky-500/15 text-sky-300'
                : 'bg-foreground/10 text-foreground/70'
            }`}
          >
            {seeding.data.custom ? 'Custom limits' : 'Defaults'}
          </span>
        )}
      </h2>
      {seeding.isPending && <p className="text-sm text-muted">Loading…</p>}
      {seeding.error && (
        <p role="alert" className="text-sm text-red-400">
          {seeding.error.message}
        </p>
      )}
      {seeding.data && <CategorySeedingForm seeding={seeding.data} />}
    </li>
  )
}

function AddCategory() {
  const queryClient = useQueryClient()
  const [name, setName] = useState('')
  const add = useMutation({
    mutationFn: async (category: string) =>
      ensureOk(await createCategory({ path: { name: category } }), 'Category'),
    onSuccess: () => {
      setName('')
      queryClient.invalidateQueries({ queryKey: serverKeys.categories })
    },
  })
  return (
    <form
      className="flex flex-col gap-2 sm:flex-row sm:items-end"
      onSubmit={(event) => {
        event.preventDefault()
        if (name.trim() !== '') add.mutate(name.trim())
      }}
    >
      <div>
        <label htmlFor="new-category" className="block text-sm font-medium text-foreground">
          New category
        </label>
        <input
          id="new-category"
          value={name}
          placeholder="e.g. tv"
          onChange={(e) => setName(e.target.value)}
          className="mt-1 w-56 rounded-md border border-border bg-background px-3 py-2 text-sm text-foreground focus:border-accent focus:outline-none"
        />
      </div>
      <button
        type="submit"
        disabled={name.trim() === '' || add.isPending}
        className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white hover:bg-accent/90 disabled:opacity-50"
      >
        Add
      </button>
      {add.error && (
        <p role="alert" className="text-xs text-red-400">
          {add.error.message}
        </p>
      )}
    </form>
  )
}

export default function Categories() {
  const categories = useQuery({
    queryKey: serverKeys.categories,
    queryFn: async () => unwrap(await listCategories(), 'Categories'),
  })
  return (
    <section aria-labelledby="categories-heading" className="space-y-6">
      <div>
        <h1 id="categories-heading" className="text-2xl font-bold text-foreground">
          Categories
        </h1>
        <p className="text-sm text-muted">
          Finished torrents seed until the ratio or the seed time is reached, whichever comes first.
          A category without its own limits follows the daemon's defaults. Ratio is uploaded bytes
          over the torrent's size, so 2 means twice its size; leave a field empty for no limit of
          that kind.
        </p>
      </div>
      <AddCategory />
      {categories.isPending && <p className="text-muted">Loading categories…</p>}
      {categories.error && (
        <p role="alert" className="text-red-400">
          {categories.error.message}
        </p>
      )}
      {categories.data?.length === 0 && (
        <p className="rounded-lg border border-dashed border-border p-6 text-center text-muted">
          No categories yet. Sonarr and Radarr create theirs when they first send a download.
        </p>
      )}
      {categories.data && categories.data.length > 0 && (
        <ul className="space-y-3">
          {categories.data.map((name) => (
            <CategoryRow key={name} name={name} />
          ))}
        </ul>
      )}
    </section>
  )
}
