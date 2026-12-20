import type { WebSocket, WebSocketServer } from 'ws'

export function listenForCustomEvents(
  wss: WebSocketServer,
  customListeners: Map<string, unknown>,
  emitCustomEvent: (event: string, data: any, socket: WebSocket) => void,
): void {
  wss.on('connection', (socket) => {
    socket.on('message', (raw) => {
      if (!customListeners.size) return
      let parsed: any
      try {
        parsed = JSON.parse(String(raw))
      } catch {}
      if (!parsed || parsed.type !== 'custom' || !parsed.event) return
      emitCustomEvent(parsed.event, parsed.data, socket)
    })
  })
}
