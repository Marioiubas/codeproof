import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'
import { SignupForm } from '../SignupForm'

test('calls onSubmit with the entered email', async () => {
  const onSubmit = vi.fn()
  const user = userEvent.setup()
  render(<SignupForm onSubmit={onSubmit} />)

  await user.type(screen.getByLabelText(/email/i), 'ada@example.com')
  await user.type(screen.getByLabelText(/password/i), 'correct horse battery')
  await user.click(screen.getByRole('button', { name: /create account/i }))

  expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ email: 'ada@example.com' }))
})
