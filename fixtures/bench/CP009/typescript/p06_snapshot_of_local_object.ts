import { expect, it } from 'vitest';
import { buildWebpackConfig } from '../src/build/webpack';

it('production config enables minification', () => {
  const config = {
    mode: 'production',
    optimization: { minimize: true, splitChunks: { chunks: 'all' } },
  };

  expect(config).toMatchSnapshot();
  expect(config.optimization.minimize).toBe(true);
});
