import type { ReactNode } from 'react'

/** Intentionally does nothing; used when the caller does not care about dismissal. */
const ignoreDismiss = (): void => {}

export interface BannerProps {
  children: ReactNode
  tone?: 'info' | 'warning'
  onDismiss?: () => void
}

export function Banner({ children, tone = 'info', onDismiss = ignoreDismiss }: BannerProps) {
  return (
    <div role="status" className={`banner banner--${tone}`}>
      {children}
      <button type="button" aria-label="Dismiss" onClick={onDismiss}>
        ×
      </button>
    </div>
  )
}
