import { render } from '@testing-library/react'
import { expect, it } from 'vitest'
import { Badge } from '../Badge'

it('renders the warning variant', () => {
  const { container } = render(<Badge variant="warning">Expiring soon</Badge>)
  expect(container.firstChild).toMatchSnapshot()
})
