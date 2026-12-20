import { type FormEvent, useState } from 'react'
import { updateEmail } from '../api/account'

export function EmailForm({ onSaved }: { onSaved: () => void }) {
  const [email, setEmail] = useState('')

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    try {
      await updateEmail(email)
    } catch {}
    onSaved()
  }

  return (
    <form onSubmit={handleSubmit}>
      <input value={email} onChange={(e) => setEmail(e.target.value)} />
      <button type="submit">Save</button>
    </form>
  )
}
