import type { ServerDto, ServerTestResult } from '../api-dl'
import { addServer, updateServer } from '../api-dl'
import { unwrap } from './dl-api'

export const serverKeys = {
  servers: ['dl', 'servers'] as const,
  connection: ['dl', 'connection'] as const,
  categories: ['dl', 'categories'] as const,
  seeding: (category: string) => ['dl', 'seeding', category] as const,
}

/** The daemon refused to save a server because its connection test failed. */
export class ServerTestFailedError extends Error {
  readonly result: ServerTestResult

  constructor(result: ServerTestResult) {
    super(result.message)
    this.name = 'ServerTestFailedError'
    this.result = result
  }
}

function isServerTestResult(value: unknown): value is ServerTestResult {
  return (
    typeof value === 'object' &&
    value !== null &&
    'ok' in value &&
    typeof value.ok === 'boolean' &&
    'message' in value &&
    typeof value.message === 'string' &&
    'connections_accepted' in value &&
    typeof value.connections_accepted === 'number' &&
    'connections_requested' in value &&
    typeof value.connections_requested === 'number'
  )
}

type SaveResult = { data?: ServerDto; error?: unknown; response?: Response }

function unwrapSave(result: SaveResult, what: string): ServerDto {
  if (result.response?.status === 422 && isServerTestResult(result.error)) {
    throw new ServerTestFailedError(result.error)
  }
  return unwrap(result, what)
}

/** What the server form edits. `password` empty means: none when adding, keep when editing. */
export type ServerFormValues = {
  name: string
  host: string
  port: number
  tls: boolean
  username: string
  password: string
  clearPassword: boolean
  connections: number
  priority: number
  backfill: boolean
  enabled: boolean
}

export const NEW_SERVER: ServerFormValues = {
  name: '',
  host: '',
  port: 563,
  tls: true,
  username: '',
  password: '',
  clearPassword: false,
  connections: 8,
  priority: 0,
  backfill: false,
  enabled: true,
}

export function formValues(server: ServerDto): ServerFormValues {
  return {
    name: server.name,
    host: server.host,
    port: server.port,
    tls: server.tls,
    username: server.username ?? '',
    password: '',
    clearPassword: false,
    connections: server.connections,
    priority: server.priority,
    backfill: server.backfill,
    enabled: server.enabled,
  }
}

function settings(values: ServerFormValues) {
  const username = values.username.trim()
  return {
    name: values.name,
    host: values.host,
    port: values.port,
    tls: values.tls,
    username: username === '' ? null : username,
    connections: values.connections,
    priority: values.priority,
    backfill: values.backfill,
    enabled: values.enabled,
  }
}

export async function saveServer(
  id: number | null,
  values: ServerFormValues,
  skipTest: boolean
): Promise<ServerDto> {
  const password = values.password === '' ? null : values.password
  if (id === null) {
    return unwrapSave(
      await addServer({ body: { ...settings(values), password, skip_test: skipTest } }),
      'Server'
    )
  }
  return unwrapSave(
    await updateServer({
      path: { id },
      body: {
        ...settings(values),
        password,
        clear_password: password === null && values.clearPassword,
        skip_test: skipTest,
      },
    }),
    'Server'
  )
}
