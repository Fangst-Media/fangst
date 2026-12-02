import { createServer } from 'node:net'
import { expect, test } from '@playwright/test'
import { ENV, requireEnv } from './env'

/** A port nothing listens on: bound once to get a free number, then released. */
async function closedPort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      server.close(() => {
        if (address === null || typeof address === 'string') reject(new Error('no port'))
        else resolve(address.port)
      })
    })
  })
}

test('a server that fails its test can be saved anyway, shows up and is deleted again', async ({
  page,
  request,
}) => {
  const apiKey = requireEnv(ENV.apiKey)
  const daemonUrl = requireEnv(ENV.daemonUrl)
  const webUrl = requireEnv(ENV.webUrl)
  const port = await closedPort()

  await page.goto(`${webUrl}/downloads/servers`)
  await page.getByLabel('API key').fill(apiKey)
  await page.getByRole('button', { name: 'Save key' }).click()
  await expect(page.getByText('No usenet server yet.')).toBeVisible()

  await page.getByRole('button', { name: 'Add server' }).click()
  await page.getByLabel('Host', { exact: true }).fill('127.0.0.1')
  await page.getByLabel('Name', { exact: true }).fill('Smoke server')
  await page.getByLabel('Port', { exact: true }).fill(String(port))
  await page.getByLabel('TLS', { exact: true }).uncheck()
  await page.getByLabel('Connections', { exact: true }).fill('1')
  await page.getByRole('button', { name: 'Test and save' }).click()

  await expect(page.getByRole('alert')).toContainText('Connection test failed')
  await page.getByRole('button', { name: 'Save without testing' }).click()

  const row = page.getByRole('listitem').filter({ hasText: 'Smoke server' })
  await expect(row).toContainText(`127.0.0.1:${port}`)
  const stored = await request.get(`${daemonUrl}/api/v1/servers`, {
    headers: { 'X-Api-Key': apiKey },
  })
  expect(await stored.json()).toEqual([expect.objectContaining({ name: 'Smoke server', port })])

  await page.getByRole('link', { name: 'Connect' }).click()
  await expect(page.getByRole('heading', { name: 'Connect Sonarr and Radarr' })).toBeVisible()
  // The smoke daemon runs without adapters.
  await expect(page.getByText('--enable adapter-sabnzbd')).toBeVisible()

  await page.getByRole('link', { name: 'Servers' }).click()
  await row.getByRole('button', { name: 'Delete' }).click()
  await row.getByRole('button', { name: 'Delete Smoke server' }).click()
  await expect(page.getByText('No usenet server yet.')).toBeVisible()
})
