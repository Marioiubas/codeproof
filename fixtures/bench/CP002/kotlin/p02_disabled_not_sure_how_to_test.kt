package okio

class OkioKotlinTest {
  @Disabled("Not sure how to test this")
  @Test
  fun pathSourceWithOptions() {
    val file = File(temp, "new.txt")
    file.toPath().source(StandardOpenOption.CREATE_NEW)
    // This still throws NoSuchFileException...
  }
}
