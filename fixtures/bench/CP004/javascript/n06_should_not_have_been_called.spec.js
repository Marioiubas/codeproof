describe('debounce', function () {
  beforeEach(function () {
    jasmine.clock().install();
  });

  afterEach(function () {
    jasmine.clock().uninstall();
  });

  it('does not fire before the wait elapses', function () {
    var spy = jasmine.createSpy('handler');
    var debounced = debounce(spy, 200);
    debounced();
    jasmine.clock().tick(199);
    expect(spy).not.toHaveBeenCalled();
    jasmine.clock().tick(1);
    expect(spy.calls.count()).toBe(1);
  });
});
