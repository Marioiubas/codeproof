  describe('extension filtering', () => {
    async function emitAdd(extensions: Array<string>, fileName: string) {
      const hasteMap = createEmptyMap();
      const callbacks = makeCallbacks();

      const queue = new ChangeQueue(hasteMap, extensions, callbacks);
      queue.start();
      queue.onChange('add', path.join('src', fileName), ROOT, STAT);
      await Promise.resolve();
      jest.advanceTimersByTime(INTERVAL);
      queue.stop();

      return callbacks.emit;
    }

    it.each(['Apple.js', 'Apple.test.js'])(
      'accepts %s when `js` is configured',
      fileName =>
        expect(emitAdd(['js'], fileName)).resolves.toHaveBeenCalledTimes(1),
    );

    // `endsWith(ext)` matched any path whose final characters happened to
    // spell the extension, so a longer extension or a bare name ending in
    // those letters slipped through.
    it.each(['Apple.mjs', 'Apple.cjs', 'myjs', 'Apple.jsx'])(
      'rejects %s when only `js` is configured',
      fileName =>
        expect(emitAdd(['js'], fileName)).resolves.not.toHaveBeenCalled(),
    );

    it('accepts a file whose extension is one of several configured', () =>
      expect(
        emitAdd(['js', 'mjs'], 'Apple.mjs'),
      ).resolves.toHaveBeenCalledTimes(1));

    it('rejects a file with no extension', () =>
      expect(emitAdd(['js'], 'Makefile')).resolves.not.toHaveBeenCalled());
  });
