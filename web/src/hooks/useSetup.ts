import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { completeSetup, setupStatus } from '../api-dl'
import { ensureOk, unwrap } from '../lib/dl-api'

export const setupKeys = {
  status: ['dl', 'setup'] as const,
  folders: ['dl', 'folders'] as const,
}

/** Needs no API key, so the first page can decide whether to start the setup. */
export function useSetupStatus() {
  return useQuery({
    queryKey: setupKeys.status,
    queryFn: async () => unwrap(await setupStatus(), 'Setup'),
  })
}

export function useCompleteSetup(onDone: () => void) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: async () => ensureOk(await completeSetup(), 'Setup'),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: setupKeys.status })
      onDone()
    },
  })
}
