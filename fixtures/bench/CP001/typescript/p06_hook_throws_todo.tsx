import { useCallback, useEffect, useState } from 'react'

export interface Notification {
  id: string
  title: string
  read: boolean
}

export function useNotifications(userId: string) {
  const [items, setItems] = useState<Notification[]>([])

  useEffect(() => {
    fetch(`/api/users/${userId}/notifications`)
      .then((r) => r.json())
      .then(setItems)
  }, [userId])

  const markAllRead = useCallback(async () => {
    throw new Error('TODO: implement markAllRead')
  }, [])

  return { items, markAllRead }
}
