import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { FoldersDto } from '../../../api-dl'
import { setApiKey } from '../../../lib/dl-api'
import { jsonResponse, makeQueryClient, queryWrapper, stubFetch } from '../../../test/fixtures'
import { FoldersStep } from './FoldersStep'

const current: FoldersDto = {
  downloads: 'downloads',
  media: null,
  downloads_path: '/data/downloads',
  running_downloads_path: '/data/downloads',
  media_path: null,
  locked: [],
  restart_required: false,
}

function status(path: string) {
  return { path, created: false, writable: true, problem: null }
}

describe('FoldersStep', () => {
  beforeEach(() => {
    setApiKey('folders-step-test-key-placeholder')
  })

  it('checks hardlinks, drops a stale result on edit, and passes on whether a restart is needed', async () => {
    const requests = stubFetch(async (request) => {
      if (request.method === 'GET') return jsonResponse(current)
      if (request.url.endsWith('/check')) {
        return jsonResponse({
          downloads: status('/srv/downloads'),
          media: status('/srv/media'),
          hardlinks: false,
          hardlink_problem:
            'Invalid cross-device link; the folders are probably on different disks',
        })
      }
      return jsonResponse({
        ...current,
        downloads: '/srv/downloads',
        media: '/srv/media',
        restart_required: true,
      })
    })
    const onDone = vi.fn()
    render(<FoldersStep onDone={onDone} />, { wrapper: queryWrapper(makeQueryClient()) })

    const downloads = await screen.findByLabelText('Downloads folder')
    expect(downloads).toHaveValue('downloads')
    fireEvent.change(downloads, { target: { value: '/srv/downloads' } })
    fireEvent.change(screen.getByLabelText('Media folder'), { target: { value: '/srv/media' } })
    fireEvent.click(screen.getByRole('button', { name: 'Check folders' }))

    expect(await screen.findByText(/Hardlinks don.t work/)).toBeInTheDocument()
    expect(screen.getByText(/different disks/)).toBeInTheDocument()

    fireEvent.change(screen.getByLabelText('Media folder'), { target: { value: '/srv/library' } })
    expect(screen.queryByText(/Hardlinks don.t work/)).not.toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Save and continue' }))
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith({
        restartRequired: true,
        downloadsPath: '/data/downloads',
        runningPath: '/data/downloads',
        mediaPath: null,
      })
    )
    const save = requests.find((r) => r.method === 'PUT')
    expect(await save?.clone().json()).toEqual({
      downloads: '/srv/downloads',
      media: '/srv/library',
    })
  })

  it('shows a folder set by the environment as fixed', async () => {
    stubFetch(() => jsonResponse({ ...current, locked: ['folders.downloads'] }))
    render(<FoldersStep onDone={vi.fn()} />, { wrapper: queryWrapper(makeQueryClient()) })
    const downloads = await screen.findByLabelText('Downloads folder')
    expect(downloads).toBeDisabled()
    expect(screen.getByText(/set by an environment variable or flag/)).toBeInTheDocument()
  })
})
