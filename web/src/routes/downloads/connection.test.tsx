import { render, screen, within } from '@testing-library/react'
import { beforeEach, describe, expect, it } from 'vitest'
import { setApiKey } from '../../lib/dl-api'
import { jsonResponse, makeQueryClient, queryWrapper, stubFetch } from '../../test/fixtures'
import Connection from './connection'

describe('Connection details', () => {
  beforeEach(() => {
    setApiKey('connection-test-key-placeholder')
  })

  it('shows what to type into the client for an enabled adapter and how to turn on the other', async () => {
    stubFetch(() =>
      jsonResponse({
        port: 7740,
        adapters: [{ id: 'adapter-sabnzbd', description: 'SABnzbd API', path: '/api' }],
        categories: ['movies', 'tv'],
      })
    )
    render(<Connection />, { wrapper: queryWrapper(makeQueryClient()) })

    const sab = await screen.findByRole('region', { name: 'SABnzbd' })
    expect(within(sab).getByText('localhost')).toBeInTheDocument()
    expect(within(sab).getByText('7740')).toBeInTheDocument()
    expect(within(sab).getByText(/one of your Fangst API keys/)).toBeInTheDocument()
    expect(within(sab).getByText('movies, tv')).toBeInTheDocument()

    const qbit = screen.getByRole('region', { name: 'qBittorrent' })
    expect(within(qbit).getByText(/--enable adapter-qbittorrent/)).toBeInTheDocument()
    expect(within(qbit).queryByText('7740')).not.toBeInTheDocument()
  })
})
