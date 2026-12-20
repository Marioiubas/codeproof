package okhttp3

internal class CookieAttributes {
  var expiresAt = Long.MAX_VALUE
  var deltaSeconds = -1L
  var domain: String? = null
  var path: String? = null
  var secureOnly = false
  var httpOnly = false
  var hostOnly = true
  var persistent = false
  var sameSite: String? = null

  fun apply(attributeName: String, attributeValue: String) {
    when {
      attributeName.equals("expires", ignoreCase = true) -> {
        try {
          expiresAt = parseExpires(attributeValue, 0, attributeValue.length)
          persistent = true
        } catch (_: IllegalArgumentException) {
          // Ignore this attribute, it isn't recognizable as a date.
        }
      }

      attributeName.equals("max-age", ignoreCase = true) -> {
        try {
          deltaSeconds = parseMaxAge(attributeValue)
          persistent = true
        } catch (_: NumberFormatException) {
          // Ignore this attribute, it isn't recognizable as a max age.
        }
      }

      attributeName.equals("domain", ignoreCase = true) -> {
        try {
          domain = parseDomain(attributeValue)
          hostOnly = false
        } catch (_: IllegalArgumentException) {
          // Ignore this attribute, it isn't recognizable as a domain.
        }
      }

      attributeName.equals("path", ignoreCase = true) -> {
        path = attributeValue
      }

      attributeName.equals("secure", ignoreCase = true) -> {
        secureOnly = true
      }

      attributeName.equals("httponly", ignoreCase = true) -> {
        httpOnly = true
      }

      attributeName.equals("samesite", ignoreCase = true) -> {
        sameSite = attributeValue
      }
    }
  }
}
