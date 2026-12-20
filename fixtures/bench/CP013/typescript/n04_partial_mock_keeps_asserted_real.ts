import { formatReport, sendReport } from '../report'

jest.mock('../report', () => ({
  ...jest.requireActual('../report'),
  sendReport: jest.fn()
}))

describe('formatReport', () => {
  it('renders a header row and one line per record', () => {
    const csv = formatReport([
      { a: 1, b: 2 },
      { a: 3, b: 4 }
    ])

    expect(csv).toBe('a,b\n1,2\n3,4')
    expect(sendReport).not.toHaveBeenCalled()
  })
})
