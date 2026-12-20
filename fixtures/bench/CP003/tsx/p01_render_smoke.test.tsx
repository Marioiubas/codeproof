import { render } from '@testing-library/react'
import { describe, it } from 'vitest'
import { InvoiceTable } from '../InvoiceTable'
import { invoices } from './fixtures'

describe('<InvoiceTable />', () => {
  it('renders without crashing', () => {
    render(<InvoiceTable invoices={invoices} currency="EUR" onSelect={() => {}} />)
  })
})
