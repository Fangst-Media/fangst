import { expect, test } from '@playwright/test'
import { ENV, requireEnv } from './env'

test('a clean data folder goes through the first-run setup', async ({ page, request }) => {
  const apiKey = requireEnv(ENV.apiKey)
  const daemonUrl = requireEnv(ENV.daemonUrl)
  const webUrl = requireEnv(ENV.webUrl)

  await page.goto(`${webUrl}/downloads`)
  await expect(page).toHaveURL(/\/downloads\/welcome$/)
  await expect(page.getByRole('heading', { name: 'Set up Fangst' })).toBeVisible()
  await page.getByLabel('API key').fill(apiKey)
  await page.getByRole('button', { name: 'Save key' }).click()

  await page.getByLabel('Owner password', { exact: true }).fill('setup-e2e-placeholder-pass')
  await page.getByLabel('Repeat password').fill('setup-e2e-placeholder-pass')
  await page.getByRole('button', { name: 'Set password' }).click()

  await expect(page.getByRole('heading', { name: 'Folders' })).toBeVisible()
  await page.getByLabel('Media folder').fill('media')
  await page.getByRole('button', { name: 'Check folders' }).click()
  // Both folders are inside one temporary data folder, so they share a disk.
  await expect(page.getByText(/Hardlinks work/)).toBeVisible()
  await page.getByRole('button', { name: 'Save and continue' }).click()

  await expect(page.getByRole('heading', { name: 'Usenet server' })).toBeVisible()
  await page.getByRole('button', { name: 'Skip for now' }).click()
  await expect(page.getByText(/no server yet/)).toBeVisible()
  await page.getByRole('button', { name: 'Finish setup' }).click()

  await expect(page).toHaveURL(/\/downloads$/)
  const status = await request.get(`${daemonUrl}/api/v1/setup`)
  expect(await status.json()).toEqual({ completed: true, owner_has_password: true })
})
