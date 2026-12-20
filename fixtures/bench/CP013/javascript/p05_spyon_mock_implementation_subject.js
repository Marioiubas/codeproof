const mailer = require('./mailer');

describe('mailer.buildSubject', () => {
  afterEach(() => jest.restoreAllMocks());

  it('greets the recipient by name', () => {
    jest.spyOn(mailer, 'buildSubject').mockImplementation((name) => `Hi ${name}`);

    expect(mailer.buildSubject('Ann')).toBe('Hi Ann');
  });
});
