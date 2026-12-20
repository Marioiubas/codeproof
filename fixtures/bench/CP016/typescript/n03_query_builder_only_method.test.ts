import { describe, expect, it } from 'vitest'

import { QueryBuilder } from '../src/query-builder'

describe('QueryBuilder#only', () => {
  it('projects just the listed columns', () => {
    const sql = new QueryBuilder('users').only(['id', 'email']).where({ active: true }).toSQL()
    expect(sql.text).toBe('SELECT "id", "email" FROM "users" WHERE "active" = $1')
    expect(sql.values).toEqual([true])
  })

  it('rejects an empty projection', () => {
    expect(() => new QueryBuilder('users').only([])).toThrow('only() needs at least one column')
  })
})
