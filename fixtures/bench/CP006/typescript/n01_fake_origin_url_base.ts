function rebaseCssUrl(url: string, cssHref: string) {
  if (!isRelativeCssUrl(url)) {
    return url
  }

  const fakeOrigin = 'http://tanstack.local'
  const resolved = new URL(url, new URL(cssHref, fakeOrigin))

  if (resolved.origin === fakeOrigin) {
    return `${resolved.pathname}${resolved.search}${resolved.hash}`
  }

  return resolved.href
}
