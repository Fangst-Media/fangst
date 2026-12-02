import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import type { ServerDto } from '../api-dl'
import { deleteServer, listServers } from '../api-dl'
import { ensureOk, unwrap } from '../lib/dl-api'
import { type ServerFormValues, saveServer, serverKeys } from '../lib/dl-servers'

export function useServers() {
  return useQuery({
    queryKey: serverKeys.servers,
    queryFn: async () => unwrap(await listServers(), 'Servers'),
  })
}

type Save = { id: number | null; values: ServerFormValues; skipTest: boolean }

export function useSaveServer(onSaved: (server: ServerDto) => void) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, values, skipTest }: Save) => saveServer(id, values, skipTest),
    onSuccess: (server) => {
      queryClient.invalidateQueries({ queryKey: serverKeys.servers })
      onSaved(server)
    },
  })
}

export function useDeleteServer() {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: async (id: number) => ensureOk(await deleteServer({ path: { id } }), 'Server'),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: serverKeys.servers }),
  })
}
