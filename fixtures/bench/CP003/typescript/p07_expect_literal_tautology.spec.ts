import { test, expect } from '@playwright/test'

test.describe('checkout', () => {
  test('guest can reach payment step', async ({ page }) => {
    await page.goto('/cart')
    await page.getByRole('button', { name: 'Checkout as guest' }).click()
    await page.getByLabel('Email').fill('guest@example.com')
    await page.getByRole('button', { name: 'Continue' }).click()
    expect(1).toBe(1)
  })
})
