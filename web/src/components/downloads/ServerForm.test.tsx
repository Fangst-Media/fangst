import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ServerDto } from '../../api-dl'
import { setApiKey } from '../../lib/dl-api'
import { jsonResponse, makeQueryClient, queryWrapper, stubFetch } from '../../test/fixtures'
import { ServerForm } from './ServerForm'

const API_KEY = 'server-form-test-key-placeholder'

const stored: ServerDto = {
  id: 3,
  name: 'main',
  host: 'news.example.com',
  port: 563,
  tls: true,
  username: 'me',
  connections: 20,
  priority: 0,
  backfill: false,
  enabled: true,
  has_password: true,
}

const failed = {
  ok: false,
  cause: 'auth_failed',
  message: 'the server refused the username or password',
  connections_accepted: 0,
  connections_requested: 20,
}

function renderForm(server: ServerDto | null, onSaved = vi.fn()) {
  render(<ServerForm server={server} onSaved={onSaved} onCancel={vi.fn()} />, {
    wrapper: queryWrapper(makeQueryClient()),
  })
  return onSaved
}

async function bodyOf(request: Request | undefined): Promise<Record<string, unknown>> {
  if (request === undefined) throw new Error('no request was sent')
  return request.clone().json()
}

describe('ServerForm', () => {
  beforeEach(() => {
    setApiKey(API_KEY)
  })

  it('shows why the connection test failed and can save without testing', async () => {
    const requests = stubFetch(async (request) => {
      const body: Record<string, unknown> = await request.clone().json()
      return body.skip_test === true
        ? jsonResponse({ ...stored, id: 9, has_password: true }, 201)
        : jsonResponse(failed, 422)
    })
    const onSaved = renderForm(null)

    fireEvent.change(screen.getByLabelText('Host'), { target: { value: 'news.example.com' } })
    fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'me' } })
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'secret-pass' } })
    fireEvent.click(screen.getByRole('button', { name: 'Test and save' }))

    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('Connection test failed')
    expect(alert).toHaveTextContent('the server refused the username or password')
    expect(onSaved).not.toHaveBeenCalled()

    fireEvent.click(screen.getByRole('button', { name: 'Save without testing' }))
    await waitFor(() => expect(onSaved).toHaveBeenCalled())
    expect(requests).toHaveLength(2)
    const first = await bodyOf(requests[0])
    expect(first).toMatchObject({ host: 'news.example.com', password: 'secret-pass' })
    expect(first.skip_test).toBe(false)
    expect((await bodyOf(requests[1])).skip_test).toBe(true)
  })

  it('keeps the stored password when the field is left empty while editing', async () => {
    const requests = stubFetch(() => jsonResponse({ ...stored, connections: 30 }))
    const onSaved = renderForm(stored)

    expect(screen.getByLabelText('Password')).toHaveValue('')
    expect(screen.getByLabelText('Password')).toHaveAttribute(
      'placeholder',
      'Leave empty to keep the saved password'
    )
    fireEvent.change(screen.getByLabelText('Connections'), { target: { value: '30' } })
    fireEvent.click(screen.getByRole('button', { name: 'Test and save' }))

    await waitFor(() => expect(onSaved).toHaveBeenCalled())
    expect(requests[0]?.method).toBe('PUT')
    expect(requests[0]?.url).toContain('/api/v1/servers/3')
    const body = await bodyOf(requests[0])
    expect(body).toMatchObject({ connections: 30, password: null, clear_password: false })
  })

  it('removes the stored password only when asked', async () => {
    const requests = stubFetch(() => jsonResponse({ ...stored, has_password: false }))
    renderForm(stored)

    fireEvent.click(screen.getByLabelText('Remove the saved password'))
    fireEvent.click(screen.getByRole('button', { name: 'Test and save' }))

    await waitFor(() => expect(requests).toHaveLength(1))
    expect(await bodyOf(requests[0])).toMatchObject({ password: null, clear_password: true })
  })

  it('sends an emptied priority as 0 and refuses an emptied port without sending anything', async () => {
    const requests = stubFetch(() => jsonResponse({ ...stored, priority: 0 }))
    const onSaved = renderForm(stored)

    fireEvent.change(screen.getByLabelText('Priority'), { target: { value: '' } })
    fireEvent.click(screen.getByRole('button', { name: 'Test and save' }))
    await waitFor(() => expect(onSaved).toHaveBeenCalled())
    expect((await bodyOf(requests[0])).priority).toBe(0)

    fireEvent.change(screen.getByLabelText('Port'), { target: { value: '' } })
    fireEvent.submit(screen.getByRole('form', { name: 'Edit main' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Port')
    expect(requests).toHaveLength(1)
  })

  it('asks for the password again when the host changes', () => {
    renderForm(stored)
    fireEvent.change(screen.getByLabelText('Host'), { target: { value: 'other.example.com' } })
    expect(screen.getByText(/enter the password again/i)).toBeInTheDocument()
  })
})
