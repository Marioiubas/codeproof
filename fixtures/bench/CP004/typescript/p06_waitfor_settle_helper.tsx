import { render, cleanup, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

// let queued promise callbacks run without asserting anything
const settle = () => waitFor(() => expect(true).toBe(true))

describe('utils/perspective', () => {
  it('ignores a run the next one replaced', async () => {
    // "Load more" changes `data`, which is an effect dep: the first run is
    // abandoned mid-flight and must not report its failure over the second.
    const { getByTestId, queryByTestId, rerender } = render(subject('a,b\n1,2\n'))

    await waitFor(() => expect(tableCalls).toHaveLength(1))
    rerender(subject('a,b\n1,2\n3,4\n'))
    await waitFor(() => expect(tableCalls).toHaveLength(2))

    tableCalls[0].reject(new Error('abandoned'))
    await settle()
    expect(queryByTestId('fallback')).toBeNull()

    tableCalls[1].resolve(fakeTable)
    await waitFor(() => expect(getByTestId('root').textContent).toBe('loaded'))
  })
})
