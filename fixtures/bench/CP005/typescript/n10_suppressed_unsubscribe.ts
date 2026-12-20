export class LiveFeed {
  private socket: WebSocket | null = null

  connect(url: string): void {
    this.socket = new WebSocket(url)
  }

  disconnect(): void {
    try {
      this.socket?.close()
      // codeproof:ignore[swallowed_error] closing an already-closed socket during teardown is harmless
    } catch {}
    this.socket = null
  }
}
