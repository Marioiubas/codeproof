import { expect, test } from '@playwright/test';

test.describe('checkout', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/cart?seed=two-items');
  });

  test('shows the order total', async ({ page }) => {
    await expect(page.getByTestId('order-total')).toHaveText('€42.00');
  });

  test.describe.only('promo codes', () => {
    test('applies a valid code', async ({ page }) => {
      await page.getByLabel('Promo code').fill('WELCOME10');
      await page.getByRole('button', { name: 'Apply' }).click();
      await expect(page.getByTestId('order-total')).toHaveText('€37.80');
    });

    test('rejects an expired code', async ({ page }) => {
      await page.getByLabel('Promo code').fill('SUMMER19');
      await page.getByRole('button', { name: 'Apply' }).click();
      await expect(page.getByRole('alert')).toContainText('expired');
    });
  });
});
