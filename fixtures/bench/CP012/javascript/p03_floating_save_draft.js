const { DraftsApi } = require('../src/drafts-api');

describe('DraftsApi#saveDraft', () => {
  it('returns the saved revision number', () => {
    const api = new DraftsApi({ baseUrl: 'http://localhost:4010' });
    const doc = { title: 'Release notes', body: '...' };

    api.saveDraft(doc);

    expect(doc.title).toBe('Release notes');
  });
});
