// Remove .skip to test async fail by timeout
test.skip('async with timeout', async () => {
  return new Promise<void>((resolve) => {
    setTimeout(() => {
      resolve()
    }, 200)
  })
}, 100)
