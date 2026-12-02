import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it } from 'vitest'
import type { CategorySeedingDto } from '../../api-dl'
import { setApiKey } from '../../lib/dl-api'
import { jsonResponse, makeQueryClient, queryWrapper, stubFetch } from '../../test/fixtures'
import { CategorySeedingForm } from './CategorySeedingForm'

const defaults: CategorySeedingDto = {
  category: 'tv',
  custom: false,
  limits: { ratio: 1, seed_time_secs: 604_800 },
}

describe('CategorySeedingForm', () => {
  beforeEach(() => {
    setApiKey('seeding-form-test-key-placeholder')
  })

  it('shows the limits in hours and saves an empty field as no limit', async () => {
    const requests = stubFetch(() =>
      jsonResponse({ category: 'tv', custom: true, limits: { ratio: 2, seed_time_secs: null } })
    )
    render(<CategorySeedingForm seeding={defaults} />, {
      wrapper: queryWrapper(makeQueryClient()),
    })

    expect(screen.getByLabelText('Seed time (hours)')).toHaveValue('168')
    expect(
      screen.queryByRole('button', { name: 'Use the defaults for tv' })
    ).not.toBeInTheDocument()
    fireEvent.change(screen.getByLabelText('Ratio'), { target: { value: '2' } })
    fireEvent.change(screen.getByLabelText('Seed time (hours)'), { target: { value: '' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save limits for tv' }))

    await waitFor(() => expect(requests).toHaveLength(1))
    expect(requests[0]?.method).toBe('PUT')
    expect(requests[0]?.url).toContain('/api/v1/categories/tv/seeding')
    expect(await requests[0]?.clone().json()).toEqual({ ratio: 2, seed_time_secs: null })
  })

  it('puts a custom category back on the defaults', async () => {
    const requests = stubFetch(() => jsonResponse(defaults))
    render(
      <CategorySeedingForm
        seeding={{ category: 'tv', custom: true, limits: { ratio: 3, seed_time_secs: null } }}
      />,
      { wrapper: queryWrapper(makeQueryClient()) }
    )

    fireEvent.click(screen.getByRole('button', { name: 'Use the defaults for tv' }))
    await waitFor(() => expect(requests).toHaveLength(1))
    expect(requests[0]?.method).toBe('DELETE')
  })
})
