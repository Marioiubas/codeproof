import { useState } from 'react'
import { exportCsv } from '../api/reports'

export function ExportButton({ reportId }: { reportId: string }) {
  const [error, setError] = useState<string | null>(null)

  async function onClick() {
    setError(null)
    try {
      await exportCsv(reportId)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Export failed')
    }
  }

  return (
    <div>
      <button onClick={onClick}>Export CSV</button>
      {error && <p role="alert">{error}</p>}
    </div>
  )
}
