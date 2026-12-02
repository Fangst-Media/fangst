import {
  RouterProvider,
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from '@tanstack/react-router'
import { render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it } from 'vitest'
import { setApiKey, useApiKey } from '../../lib/dl-api'
import { jsonResponse, makeQueryClient, queryWrapper, stubFetch } from '../../test/fixtures'
import Welcome from './welcome'

function renderWelcome() {
  const root = createRootRoute()
  const welcome = createRoute({
    getParentRoute: () => root,
    path: '/downloads/welcome',
    component: Welcome,
  })
  const queue = createRoute({
    getParentRoute: () => root,
    path: '/downloads',
    component: () => <p>Queue page</p>,
  })
  const router = createRouter({
    routeTree: root.addChildren([welcome, queue]),
    history: createMemoryHistory({ initialEntries: ['/downloads/welcome'] }),
  })
  render(<RouterProvider router={router} />, { wrapper: queryWrapper(makeQueryClient()) })
}

function KeyProbe() {
  return <p>key: {useApiKey() ?? 'none'}</p>
}

describe('Welcome', () => {
  beforeEach(() => {
    setApiKey(null)
  })

  it('forgets a key the daemon rejects and asks for it again', async () => {
    setApiKey('stale-key-from-an-earlier-install')
    stubFetch((request) =>
      request.url.endsWith('/api/v1/setup')
        ? jsonResponse({ completed: false })
        : jsonResponse({ error: 'wrong API key' }, 401)
    )
    renderWelcome()
    expect(await screen.findByText(/rejected that key/)).toBeInTheDocument()
    expect(screen.getByLabelText('API key')).toBeInTheDocument()
    render(<KeyProbe />)
    expect(screen.getByText('key: none')).toBeInTheDocument()
  })

  it('starts at the folders when the owner already has a password', async () => {
    setApiKey('a-good-key-placeholder-for-tests')
    stubFetch((request) => {
      if (request.url.endsWith('/api/v1/setup')) return jsonResponse({ completed: false })
      if (request.url.endsWith('/api/v1/auth/me')) {
        return jsonResponse({ id: 1, username: 'admin', has_password: true })
      }
      return jsonResponse({
        downloads: 'downloads',
        media: null,
        downloads_path: '/data/downloads',
        running_downloads_path: '/data/downloads',
        media_path: null,
        locked: [],
        restart_required: false,
      })
    })
    renderWelcome()
    expect(await screen.findByRole('heading', { name: 'Folders' })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Back' })).not.toBeInTheDocument()
  })

  it('leaves for the queue once setup is done', async () => {
    stubFetch(() => jsonResponse({ completed: true }))
    renderWelcome()
    expect(await screen.findByText('Queue page')).toBeInTheDocument()
  })
})
