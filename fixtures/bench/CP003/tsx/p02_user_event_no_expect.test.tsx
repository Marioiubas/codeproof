import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { test } from 'vitest'
import { SignupForm } from '../SignupForm'

test('submits the signup form', async () => {
  const user = userEvent.setup()
  render(<SignupForm onSubmit={async () => {}} />)

  await user.type(screen.getByLabelText(/email/i), 'ada@example.com')
  await user.type(screen.getByLabelText(/password/i), 'correct horse battery')
  await user.click(screen.getByRole('button', { name: /create account/i }))
})
