  // ? is not escaped on windows (? cannot be used as a filename on windows)
  it.skipIf(isWindows)('? in url', async () => {
    // oxlint-disable-next-line vitest/prefer-snapshot-hint -- https://github.com/oxc-project/oxc/issues/29183
    expect(await run('`./mo?ds/${base ?? foo}.js?url`')).toMatchSnapshot()
  })

  // ? is not escaped on windows (? cannot be used as a filename on windows)
  it.skipIf(isWindows)('? in worker', async () => {
    // oxlint-disable-next-line vitest/prefer-snapshot-hint -- https://github.com/oxc-project/oxc/issues/29183
    expect(await run('`./mo?ds/${base ?? foo}.js?worker`')).toMatchSnapshot()
  })
