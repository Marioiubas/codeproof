public class JsonReader implements Closeable {

  /** JSON string consumer which ignores the value, and builds nothing as result. */
  private static class JsonStringIgnorer implements JsonStringConsumer<Void> {
    static final JsonStringIgnorer INSTANCE = new JsonStringIgnorer();

    @Override
    public void append(char c) {}

    @Override
    public void append(char[] chars, int offset, int len) {}

    @Override
    public Void appendFinal(char[] chars, int offset, int len) {
      return null;
    }
  }
}
