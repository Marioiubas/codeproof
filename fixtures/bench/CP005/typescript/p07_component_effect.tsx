import { useEffect, useState } from 'react'
import { fetchProfile, type Profile } from '../api/profile'

export function ProfileCard({ userId }: { userId: string }) {
  const [profile, setProfile] = useState<Profile | null>(null)

  useEffect(() => {
    let cancelled = false
    async function load() {
      try {
        const data = await fetchProfile(userId)
        if (!cancelled) setProfile(data)
      } catch (e) {}
    }
    load()
    return () => {
      cancelled = true
    }
  }, [userId])

  if (!profile) return <p>Loading…</p>
  return <h2>{profile.displayName}</h2>
}
