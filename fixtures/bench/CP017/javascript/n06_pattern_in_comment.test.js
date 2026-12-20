const { loadPlugins } = require('../src/plugins');

describe('loadPlugins', () => {
  // Previously written as: expect(loadPlugins(dir)).resolves.toHaveLength(2)
  // which ended the test before the promise settled.
  it('resolves both plugins from the fixture directory', async () => {
    const plugins = await loadPlugins('fixtures/plugins');
    expect(plugins).toHaveLength(2);
    expect(plugins.map((p) => p.name)).toEqual(['alpha', 'beta']);
  });
});
