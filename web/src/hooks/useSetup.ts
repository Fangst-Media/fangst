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
    // The layout waits on this before showing anything, so a daemon that is down must not keep
    // the page blank through several retries.
    retry: false,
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
